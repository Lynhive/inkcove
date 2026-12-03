// Package auth verifies device request signatures (DESIGN.md §6.5).
//
// Every authenticated request carries:
//
//	Mochi-Device:    device id (32 hex), or "enroll" for enrollment
//	Mochi-Timestamp: unix seconds
//	Mochi-Nonce:     32 hex characters, random per request
//	Mochi-Signature: Ed25519 signature (128 hex) over CanonicalRequest
//
// The signature binds method, path, query, body digest, time and nonce, so a
// captured request cannot be altered or replayed: replays inside the clock
// window are caught by the nonce cache, and replays across a server restart
// are caught because timestamps before the process start are refused.
package auth

import (
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"strconv"
	"strings"
	"sync"
	"time"

	"mochi/sync-server/internal/ids"
)

const (
	HeaderDevice    = "Mochi-Device"
	HeaderTimestamp = "Mochi-Timestamp"
	HeaderNonce     = "Mochi-Nonce"
	HeaderSignature = "Mochi-Signature"
	HeaderProtocol  = "Mochi-Sync-Protocol"

	EnrollDevice = "enroll"
	// MaxSkew is the accepted clock difference between client and server.
	MaxSkew = 5 * time.Minute
)

var (
	ErrMissing   = errors.New("request is not signed")
	ErrMalformed = errors.New("signature headers are malformed")
	ErrClock     = errors.New("request timestamp is outside the accepted window")
	ErrReplay    = errors.New("request nonce was already used")
	ErrSignature = errors.New("request signature is invalid")
	ErrOverload  = errors.New("replay cache is full")
)

// Signed is the parsed signature header set.
type Signed struct {
	Device    string
	Timestamp int64
	Nonce     string
	Signature []byte
}

// Parse validates the header formats. It does not verify anything.
func Parse(get func(string) string) (Signed, error) {
	var s Signed
	s.Device = get(HeaderDevice)
	ts, nonce, sig := get(HeaderTimestamp), get(HeaderNonce), get(HeaderSignature)
	if s.Device == "" && ts == "" && nonce == "" && sig == "" {
		return s, ErrMissing
	}
	if s.Device != EnrollDevice && !ids.Short(s.Device) {
		return s, ErrMalformed
	}
	var err error
	if s.Timestamp, err = strconv.ParseInt(ts, 10, 64); err != nil {
		return s, ErrMalformed
	}
	if !ids.Short(nonce) {
		return s, ErrMalformed
	}
	s.Nonce = nonce
	if len(sig) != ed25519.SignatureSize*2 {
		return s, ErrMalformed
	}
	if s.Signature, err = hex.DecodeString(sig); err != nil {
		return s, ErrMalformed
	}
	return s, nil
}

// CanonicalRequest is the exact byte string a client signs. Path and query
// are the raw, still-escaped strings from the request line.
func CanonicalRequest(method, path, query string, body []byte, timestamp int64, nonce, device string) []byte {
	digest := sha256.Sum256(body)
	var b strings.Builder
	b.WriteString("mochi-sync request v1\n")
	b.WriteString(method)
	b.WriteByte('\n')
	b.WriteString(path)
	b.WriteByte('\n')
	b.WriteString(query)
	b.WriteByte('\n')
	b.WriteString(hex.EncodeToString(digest[:]))
	b.WriteByte('\n')
	b.WriteString(strconv.FormatInt(timestamp, 10))
	b.WriteByte('\n')
	b.WriteString(nonce)
	b.WriteByte('\n')
	b.WriteString(device)
	return []byte(b.String())
}

// Verifier checks timestamps, nonces and signatures.
type Verifier struct {
	Now     func() time.Time
	started int64
	nonces  *nonceCache
}

func NewVerifier(now func() time.Time, maxNonces int) *Verifier {
	return &Verifier{Now: now, started: now().Unix(), nonces: newNonceCache(maxNonces)}
}

func (v *Verifier) checkTimestampAt(ts, now int64) error {
	skew := int64(MaxSkew / time.Second)
	if ts < now-skew || ts > now+skew || ts < v.started {
		return ErrClock
	}
	return nil
}

// CheckTimestamp reports ErrClock when ts is outside the accepted window or
// predates process start.
func (v *Verifier) CheckTimestamp(ts int64) error {
	return v.checkTimestampAt(ts, v.Now().Unix())
}

// Verify checks the signature against publicKey (32 hex-decoded bytes) and
// records the nonce. The signature is verified before the nonce is consumed,
// so unauthenticated traffic cannot fill the replay cache.
func (v *Verifier) Verify(s Signed, publicKey []byte, method, path, query string, body []byte) error {
	now := v.Now().Unix()
	if err := v.checkTimestampAt(s.Timestamp, now); err != nil {
		return err
	}
	if len(publicKey) != ed25519.PublicKeySize {
		return ErrSignature
	}
	message := CanonicalRequest(method, path, query, body, s.Timestamp, s.Nonce, s.Device)
	if !ed25519.Verify(ed25519.PublicKey(publicKey), message, s.Signature) {
		return ErrSignature
	}
	// Retain the nonce for the full validity window of s.Timestamp, including
	// when the client clock is ahead of the server.
	skew := int64(MaxSkew / time.Second)
	expires := max(now, s.Timestamp) + skew + 1
	// Scope nonces by signing key so devices cannot exhaust each other's space.
	return v.nonces.add(hex.EncodeToString(publicKey)+":"+s.Nonce, expires, now)
}

type nonceCache struct {
	mu      sync.Mutex
	max     int
	entries map[string]int64 // key -> expiry (unix seconds)
	sweep   int64
}

func newNonceCache(max int) *nonceCache {
	return &nonceCache{max: max, entries: make(map[string]int64)}
}

func (c *nonceCache) add(key string, expires, now int64) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	if now >= c.sweep {
		for k, exp := range c.entries {
			if exp <= now {
				delete(c.entries, k)
			}
		}
		c.sweep = now + 30
	}
	if exp, ok := c.entries[key]; ok && exp > now {
		return ErrReplay
	}
	if len(c.entries) >= c.max {
		return ErrOverload // fail closed rather than forget nonces
	}
	c.entries[key] = expires
	return nil
}
