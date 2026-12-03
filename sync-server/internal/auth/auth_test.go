package auth

import (
	"crypto/ed25519"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"strconv"
	"testing"
	"time"

	"mochi/sync-server/internal/ids"
)

func signed(t *testing.T, key ed25519.PrivateKey, ts int64, device string, body []byte) Signed {
	t.Helper()
	nonce := ids.New()
	sig := ed25519.Sign(key, CanonicalRequest("POST", "/v1/x", "a=1", body, ts, nonce, device))
	headers := map[string]string{
		HeaderDevice: device, HeaderTimestamp: strconv.FormatInt(ts, 10),
		HeaderNonce: nonce, HeaderSignature: hex.EncodeToString(sig),
	}
	s, err := Parse(func(name string) string { return headers[name] })
	if err != nil {
		t.Fatal(err)
	}
	return s
}

func TestVerifyChecksEveryBoundField(t *testing.T) {
	now := time.Unix(1_800_000_000, 0)
	v := NewVerifier(func() time.Time { return now }, 1000)
	pub, priv, _ := ed25519.GenerateKey(rand.Reader)
	device := ids.New()
	s := signed(t, priv, now.Unix(), device, []byte("body"))
	if err := v.Verify(s, pub, "POST", "/v1/x", "a=1", []byte("body")); err != nil {
		t.Fatal(err)
	}
	if err := v.Verify(s, pub, "POST", "/v1/x", "a=1", []byte("body")); !errors.Is(err, ErrReplay) {
		t.Fatalf("replay: %v", err)
	}
	for name, check := range map[string]func(Signed) error{
		"method": func(s Signed) error { return v.Verify(s, pub, "PUT", "/v1/x", "a=1", []byte("body")) },
		"path":   func(s Signed) error { return v.Verify(s, pub, "POST", "/v1/y", "a=1", []byte("body")) },
		"query":  func(s Signed) error { return v.Verify(s, pub, "POST", "/v1/x", "a=2", []byte("body")) },
		"body":   func(s Signed) error { return v.Verify(s, pub, "POST", "/v1/x", "a=1", []byte("BODY")) },
		"device": func(s Signed) error {
			s.Device = ids.New()
			return v.Verify(s, pub, "POST", "/v1/x", "a=1", []byte("body"))
		},
	} {
		fresh := signed(t, priv, now.Unix(), device, []byte("body"))
		if err := check(fresh); !errors.Is(err, ErrSignature) {
			t.Fatalf("%s change accepted: %v", name, err)
		}
	}
	other, _, _ := ed25519.GenerateKey(rand.Reader)
	if err := v.Verify(signed(t, priv, now.Unix(), device, nil), other, "POST", "/v1/x", "a=1", nil); !errors.Is(err, ErrSignature) {
		t.Fatal("wrong key accepted")
	}
}

func TestInvalidSignaturesDoNotConsumeNonces(t *testing.T) {
	now := time.Unix(1_800_000_000, 0)
	v := NewVerifier(func() time.Time { return now }, 1000)
	pub, priv, _ := ed25519.GenerateKey(rand.Reader)
	s := signed(t, priv, now.Unix(), ids.New(), nil)
	if err := v.Verify(s, pub, "POST", "/v1/x", "a=1", []byte("forged")); !errors.Is(err, ErrSignature) {
		t.Fatal(err)
	}
	if err := v.Verify(s, pub, "POST", "/v1/x", "a=1", nil); err != nil {
		t.Fatalf("an attacker must not be able to burn a nonce: %v", err)
	}
}

func TestNonceCacheExpiresAndFailsClosedWhenFull(t *testing.T) {
	c := newNonceCache(2)
	if c.add("a", 100, 0) != nil || c.add("b", 100, 0) != nil {
		t.Fatal("adds")
	}
	if !errors.Is(c.add("c", 100, 0), ErrOverload) {
		t.Fatal("a full cache must refuse rather than forget")
	}
	if err := c.add("c", 200, 101); err != nil {
		t.Fatalf("expired entries are swept: %v", err)
	}
	if err := c.add("a", 300, 101); err != nil {
		t.Fatal("an expired nonce may be reused once outside the window")
	}
}

func TestParseRejectsMalformedHeaders(t *testing.T) {
	good := map[string]string{
		HeaderDevice: ids.New(), HeaderTimestamp: "1", HeaderNonce: ids.New(),
		HeaderSignature: hex.EncodeToString(make([]byte, 64)),
	}
	if _, err := Parse(func(string) string { return "" }); !errors.Is(err, ErrMissing) {
		t.Fatal("missing")
	}
	for header, value := range map[string]string{
		HeaderDevice: "../x", HeaderTimestamp: "soon", HeaderNonce: "short", HeaderSignature: "zz",
	} {
		h := map[string]string{}
		for k, v := range good {
			h[k] = v
		}
		h[header] = value
		if _, err := Parse(func(name string) string { return h[name] }); !errors.Is(err, ErrMalformed) {
			t.Fatalf("%s=%q accepted", header, value)
		}
	}
}

func TestClockAheadRequestCannotBeReplayedAcrossWindow(t *testing.T) {
	now := time.Unix(1_800_000_000, 0)
	v := NewVerifier(func() time.Time { return now }, 1000)
	pub, priv, _ := ed25519.GenerateKey(rand.Reader)
	device := ids.New()
	// Client clock is 4 minutes ahead of server (within 5-minute MaxSkew).
	aheadTS := now.Add(4 * time.Minute).Unix()
	s := signed(t, priv, aheadTS, device, []byte("body"))
	if err := v.Verify(s, pub, "POST", "/v1/x", "a=1", []byte("body")); err != nil {
		t.Fatalf("initial clock-ahead request should succeed: %v", err)
	}
	// Advance past initial now + MaxSkew (302s) while aheadTS is still valid
	// (valid until aheadTS + 5m = now + 9m). Nonce must still reject replay.
	now = now.Add(5*time.Minute + 2*time.Second)
	if err := v.Verify(s, pub, "POST", "/v1/x", "a=1", []byte("body")); !errors.Is(err, ErrReplay) {
		t.Fatalf("expected ErrReplay while timestamp is still valid, got %v", err)
	}
	// Once past aheadTS + MaxSkew, timestamp check itself rejects it.
	now = time.Unix(aheadTS, 0).Add(MaxSkew + 2*time.Second)
	if err := v.Verify(s, pub, "POST", "/v1/x", "a=1", []byte("body")); !errors.Is(err, ErrClock) {
		t.Fatalf("expected ErrClock after timestamp window closes, got %v", err)
	}
}
