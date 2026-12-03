package api

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"net/netip"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"mochi/sync-server/internal/auth"
	"mochi/sync-server/internal/blobstore"
	"mochi/sync-server/internal/config"
	"mochi/sync-server/internal/gc"
	"mochi/sync-server/internal/ids"
	"mochi/sync-server/internal/metrics"
	"mochi/sync-server/internal/store"
)

type env struct {
	t     *testing.T
	srv   *httptest.Server
	store *store.Store
	blobs *blobstore.Store
	dir   string
	clock time.Time
}

func newEnv(t *testing.T, tweak ...func(*config.Config)) *env {
	t.Helper()
	dir := t.TempDir()
	e := &env{t: t, dir: dir, clock: time.Now().Add(time.Hour)}
	st, err := store.Open(context.Background(), filepath.Join(dir, "db"))
	if err != nil {
		t.Fatal(err)
	}
	st.Now = func() time.Time { return e.clock }
	blobs, err := blobstore.Open(filepath.Join(dir, "blobs"))
	if err != nil {
		t.Fatal(err)
	}
	cfg := config.Config{
		DataDir: dir, Limits: config.DefaultLimits(), MaxNonces: 10_000, DeviceRate: 1000, DeviceBurst: 1000,
		AnonRate: 1000, AnonBurst: 1000, MaxTokenTTL: 24 * time.Hour, PairingTTL: 10 * time.Minute,
	}
	for _, f := range tweak {
		f(&cfg)
	}
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	e.srv = httptest.NewServer(New(cfg, st, blobs, metrics.New(), log))
	e.store, e.blobs = st, blobs
	t.Cleanup(func() { e.srv.Close(); st.Close() })
	return e
}

type client struct {
	e         *env
	key       ed25519.PrivateKey
	device    string
	account   string
	skew      time.Duration
	lastNonce string
}

type response struct {
	status int
	body   []byte
}

func (r response) json(t *testing.T) map[string]any {
	t.Helper()
	var out map[string]any
	if err := json.Unmarshal(r.body, &out); err != nil {
		t.Fatalf("status %d, body %q: %v", r.status, r.body, err)
	}
	return out
}

func (r response) code(t *testing.T) string {
	t.Helper()
	errObj, _ := r.json(t)["error"].(map[string]any)
	code, _ := errObj["code"].(string)
	return code
}

func (c *client) do(method, target string, body []byte, mutate ...func(*http.Request)) response {
	c.e.t.Helper()
	req, err := http.NewRequest(method, c.e.srv.URL+target, bytes.NewReader(body))
	if err != nil {
		c.e.t.Fatal(err)
	}
	ts := c.e.clock.Add(c.skew).Unix()
	var nonce [16]byte
	_, _ = rand.Read(nonce[:])
	c.lastNonce = hex.EncodeToString(nonce[:])
	device := c.device
	if device == "" {
		device = auth.EnrollDevice
	}
	msg := auth.CanonicalRequest(method, req.URL.EscapedPath(), req.URL.RawQuery, body, ts, c.lastNonce, device)
	req.Header.Set(auth.HeaderDevice, device)
	req.Header.Set(auth.HeaderTimestamp, strconv.FormatInt(ts, 10))
	req.Header.Set(auth.HeaderNonce, c.lastNonce)
	req.Header.Set(auth.HeaderSignature, hex.EncodeToString(ed25519.Sign(c.key, msg)))
	req.Header.Set(auth.HeaderProtocol, "1")
	for _, m := range mutate {
		m(req)
	}
	res, err := http.DefaultClient.Do(req)
	if err != nil {
		c.e.t.Fatal(err)
	}
	defer res.Body.Close()
	data, _ := io.ReadAll(res.Body)
	return response{res.StatusCode, data}
}

func (c *client) doJSON(method, target string, value any) response {
	body, _ := json.Marshal(value)
	return c.do(method, target, body)
}

func (e *env) newAccount() string {
	acct, err := e.store.CreateAccount(context.Background(), "acct", 0)
	if err != nil {
		e.t.Fatal(err)
	}
	return acct.ID
}

func (e *env) enroll(account string) *client {
	e.t.Helper()
	token, err := e.store.IssueToken(context.Background(), account, "test", time.Hour)
	if err != nil {
		e.t.Fatal(err)
	}
	return e.enrollWith(token)
}

func (e *env) enrollWith(token string) *client {
	e.t.Helper()
	pub, priv, _ := ed25519.GenerateKey(rand.Reader)
	c := &client{e: e, key: priv}
	res := c.doJSON("POST", "/v1/enroll", map[string]string{
		"token": token, "name": "test device", "signing_key": hex.EncodeToString(pub), "agreement_key": ids.Token(),
	})
	if res.status != http.StatusCreated {
		e.t.Fatalf("enroll: %d %s", res.status, res.body)
	}
	out := res.json(e.t)
	c.device, c.account = out["device_id"].(string), out["account_id"].(string)
	return c
}

func (c *client) createVault() string {
	vault := ids.New()
	if res := c.doJSON("POST", "/v1/vaults", map[string]string{"vault_id": vault}); res.status != http.StatusCreated {
		c.e.t.Fatalf("create vault: %d %s", res.status, res.body)
	}
	return vault
}

func randomBlob(n int) []byte {
	b := make([]byte, n)
	_, _ = rand.Read(b)
	return b
}

func sum(b []byte) string {
	s := sha256.Sum256(b)
	return hex.EncodeToString(s[:])
}

func TestInfoAndHealthNeedNoAuth(t *testing.T) {
	e := newEnv(t)
	for _, path := range []string{"/v1/info", "/healthz", "/readyz"} {
		res, err := http.Get(e.srv.URL + path)
		if err != nil || res.StatusCode != http.StatusOK {
			t.Fatalf("%s: %v %v", path, err, res.StatusCode)
		}
		res.Body.Close()
		requestID := res.Header.Get("Inkcove-Request-Id")
		if requestID == "" || requestID != res.Header.Get("Mochi-Request-Id") {
			t.Fatalf("%s: missing request id or mismatched compatibility header", path)
		}
	}
}

func TestEnrollmentRequiresProofOfKeyPossession(t *testing.T) {
	e := newEnv(t)
	account := e.newAccount()
	token, _ := e.store.IssueToken(context.Background(), account, "t", time.Hour)
	pub, _, _ := ed25519.GenerateKey(rand.Reader)
	_, otherKey, _ := ed25519.GenerateKey(rand.Reader)
	c := &client{e: e, key: otherKey}
	res := c.doJSON("POST", "/v1/enroll", map[string]string{
		"token": token, "name": "x", "signing_key": hex.EncodeToString(pub), "agreement_key": ids.Token(),
	})
	if res.status != http.StatusUnauthorized {
		t.Fatalf("enrolling a key without its signature must fail: %d", res.status)
	}
	// The failed attempt did not burn the token.
	e.enrollWith(token)
	pub2, priv2, _ := ed25519.GenerateKey(rand.Reader)
	again := &client{e: e, key: priv2}
	res = again.doJSON("POST", "/v1/enroll", map[string]string{
		"token": token, "name": "x", "signing_key": hex.EncodeToString(pub2), "agreement_key": ids.Token(),
	})
	if res.status != http.StatusUnauthorized || res.code(t) != "invalid_token" {
		t.Fatalf("token reuse: %d %s", res.status, res.body)
	}
}

func TestEnrollmentRetryRecoversLostResponse(t *testing.T) {
	e := newEnv(t)
	account := e.newAccount()
	token, err := e.store.IssueToken(context.Background(), account, "test", time.Hour)
	if err != nil {
		t.Fatal(err)
	}
	pub, priv, err := ed25519.GenerateKey(rand.Reader)
	if err != nil {
		t.Fatal(err)
	}
	c := &client{e: e, key: priv}
	body, err := json.Marshal(map[string]string{
		"token": token, "name": "original", "signing_key": hex.EncodeToString(pub), "agreement_key": ids.Token(),
	})
	if err != nil {
		t.Fatal(err)
	}
	first := c.do("POST", "/v1/enroll", body)
	if first.status != http.StatusCreated {
		t.Fatalf("first enrollment: %d %s", first.status, first.body)
	}
	firstNonce := c.lastNonce
	// The client has not saved the first response's ids. It signs the same
	// enrollment with a fresh nonce, as after a lost HTTP response.
	again := c.do("POST", "/v1/enroll", body)
	if again.status != http.StatusCreated || !bytes.Equal(first.body, again.body) || firstNonce == c.lastNonce {
		t.Fatalf("retry must return the original ids: %d %s, original %s", again.status, again.body, first.body)
	}
	devices, err := e.store.Devices(context.Background(), account)
	if err != nil || len(devices) != 1 {
		t.Fatalf("retry created another device: %+v, %v", devices, err)
	}
	// Idempotency must still require proof of possession on every retry.
	_, otherKey, _ := ed25519.GenerateKey(rand.Reader)
	impostor := &client{e: e, key: otherKey}
	if res := impostor.do("POST", "/v1/enroll", body); res.status != http.StatusUnauthorized || res.code(t) != "unauthorized" {
		t.Fatalf("retry without the registered signing key: %d %s", res.status, res.body)
	}
	replay := c.do("POST", "/v1/enroll", body, func(r *http.Request) {
		r.Header.Set(auth.HeaderNonce, firstNonce)
		message := auth.CanonicalRequest("POST", "/v1/enroll", "", body, e.clock.Unix(), firstNonce, auth.EnrollDevice)
		r.Header.Set(auth.HeaderSignature, hex.EncodeToString(ed25519.Sign(priv, message)))
	})
	if replay.status != http.StatusUnauthorized || replay.code(t) != "replay" {
		t.Fatalf("retry with reused nonce: %d %s", replay.status, replay.body)
	}
	// Only the recovered response is needed to authenticate normal requests.
	out := again.json(t)
	c.device, c.account = out["device_id"].(string), out["account_id"].(string)
	if res := c.do("GET", "/v1/devices", nil); res.status != http.StatusOK {
		t.Fatalf("recovered device cannot authenticate: %d %s", res.status, res.body)
	}
}

func TestEnrollmentRetryRejectsInactiveDeviceAndExpiredToken(t *testing.T) {
	for _, state := range []string{"different agreement key", "revoked", "disabled", "expired"} {
		t.Run(state, func(t *testing.T) {
			e := newEnv(t)
			account := e.newAccount()
			token, err := e.store.IssueToken(context.Background(), account, "test", time.Hour)
			if err != nil {
				t.Fatal(err)
			}
			pub, priv, _ := ed25519.GenerateKey(rand.Reader)
			c := &client{e: e, key: priv}
			body := map[string]string{
				"token": token, "name": "original", "signing_key": hex.EncodeToString(pub), "agreement_key": ids.Token(),
			}
			first := c.doJSON("POST", "/v1/enroll", body)
			if first.status != http.StatusCreated {
				t.Fatalf("first enrollment: %d %s", first.status, first.body)
			}
			switch state {
			case "different agreement key":
				body["agreement_key"] = ids.Token()
			case "revoked":
				id := first.json(t)["device_id"].(string)
				if err := e.store.RevokeDevice(context.Background(), account, id, "test"); err != nil {
					t.Fatal(err)
				}
			case "disabled":
				if err := e.store.SetAccountDisabled(context.Background(), account, true); err != nil {
					t.Fatal(err)
				}
			case "expired":
				e.clock = e.clock.Add(time.Hour + time.Second)
			}
			res := c.doJSON("POST", "/v1/enroll", body)
			if res.status != http.StatusUnauthorized || res.code(t) != "invalid_token" {
				t.Fatalf("retry must fail: %d %s", res.status, res.body)
			}
		})
	}
}

func TestSignaturesBindTheWholeRequest(t *testing.T) {
	e := newEnv(t)
	c := e.enroll(e.newAccount())
	if res := c.do("GET", "/v1/vaults", nil); res.status != http.StatusOK {
		t.Fatalf("signed request: %d %s", res.status, res.body)
	}
	// Unsigned.
	res, _ := http.Get(e.srv.URL + "/v1/vaults")
	if res.StatusCode != http.StatusUnauthorized {
		t.Fatalf("unsigned: %d", res.StatusCode)
	}
	res.Body.Close()
	// Body changed after signing.
	tampered := c.do("POST", "/v1/vaults", []byte(`{"vault_id":"`+ids.New()+`"}`), func(r *http.Request) {
		r.Body = io.NopCloser(strings.NewReader(`{"vault_id":"` + ids.New() + `"}`))
	})
	if tampered.status != http.StatusUnauthorized {
		t.Fatalf("tampered body: %d", tampered.status)
	}
	// Query changed after signing.
	q := c.do("GET", "/v1/vaults?x=1", nil, func(r *http.Request) { r.URL.RawQuery = "x=2" })
	if q.status != http.StatusUnauthorized {
		t.Fatalf("tampered query: %d", q.status)
	}
	// Another device's id with this device's signature.
	other := e.enroll(c.account)
	impostor := c.do("GET", "/v1/vaults", nil, func(r *http.Request) { r.Header.Set(auth.HeaderDevice, other.device) })
	if impostor.status != http.StatusUnauthorized {
		t.Fatalf("impersonation: %d", impostor.status)
	}
	// Wrong protocol version.
	if p := c.do("GET", "/v1/vaults", nil, func(r *http.Request) { r.Header.Set(auth.HeaderProtocol, "2") }); p.status != http.StatusBadRequest {
		t.Fatalf("protocol: %d", p.status)
	}
}

func TestReplayAndClockSkewAreRejected(t *testing.T) {
	e := newEnv(t)
	c := e.enroll(e.newAccount())
	var captured *http.Request
	first := c.do("GET", "/v1/vaults", nil, func(r *http.Request) { captured = r.Clone(context.Background()) })
	if first.status != http.StatusOK {
		t.Fatal(first.status)
	}
	res, err := http.DefaultClient.Do(captured)
	if err != nil {
		t.Fatal(err)
	}
	var body map[string]any
	_ = json.NewDecoder(res.Body).Decode(&body)
	res.Body.Close()
	if res.StatusCode != http.StatusUnauthorized || body["error"].(map[string]any)["code"] != "replay" {
		t.Fatalf("replay: %d %v", res.StatusCode, body)
	}
	c.skew = -6 * time.Minute
	skewed := c.do("GET", "/v1/vaults", nil)
	if skewed.status != http.StatusUnauthorized || skewed.code(t) != "clock_skew" {
		t.Fatalf("skew: %d %s", skewed.status, skewed.body)
	}
	if skewed.json(t)["server_time"] == nil {
		t.Fatal("clock errors tell the client the server time")
	}
	c.skew = 4 * time.Minute
	if res := c.do("GET", "/v1/vaults", nil); res.status != http.StatusOK {
		t.Fatalf("small skew is tolerated: %d", res.status)
	}
}

func TestRequestsSignedBeforeServerStartAreRejected(t *testing.T) {
	e := newEnv(t)
	c := e.enroll(e.newAccount())
	// Simulate a restart: a request signed a minute before the server started
	// cannot be replayed because the nonce cache was lost.
	c.skew = -time.Minute
	if res := c.do("GET", "/v1/vaults", nil); res.status != http.StatusUnauthorized {
		t.Fatalf("pre-start timestamp: %d", res.status)
	}
}

func TestRevokedDevicesAreLockedOutImmediately(t *testing.T) {
	e := newEnv(t)
	laptop := e.enroll(e.newAccount())
	phone := e.enroll(laptop.account)
	if res := laptop.do("DELETE", "/v1/devices/"+phone.device, nil); res.status != http.StatusNoContent {
		t.Fatalf("revoke: %d %s", res.status, res.body)
	}
	if res := phone.do("GET", "/v1/vaults", nil); res.status != http.StatusForbidden || res.code(t) != "revoked" {
		t.Fatalf("revoked device: %d %s", res.status, res.body)
	}
	stranger := e.enroll(e.newAccount())
	if res := stranger.do("DELETE", "/v1/devices/"+laptop.device, nil); res.status != http.StatusNotFound {
		t.Fatalf("devices of other accounts cannot be revoked: %d", res.status)
	}
}

func TestVaultsAreIsolatedBetweenAccounts(t *testing.T) {
	e := newEnv(t)
	owner := e.enroll(e.newAccount())
	vault := owner.createVault()
	stranger := e.enroll(e.newAccount())
	for _, path := range []string{"/keyrings", "/changes", "/pairings", "/chunks/" + ids.Token()} {
		if res := stranger.do("GET", "/v1/vaults/"+vault+path, nil); res.status != http.StatusNotFound {
			t.Fatalf("%s: %d", path, res.status)
		}
	}
	if res := stranger.do("PUT", "/v1/vaults/"+vault+"/chunks/"+ids.Token(), []byte("x")); res.status != http.StatusNotFound {
		t.Fatalf("foreign upload: %d", res.status)
	}
}

func TestPathParametersAreValidated(t *testing.T) {
	e := newEnv(t)
	c := e.enroll(e.newAccount())
	vault := c.createVault()
	for _, path := range []string{
		"/v1/vaults/" + vault + "/chunks/..%2f..%2fetc",
		"/v1/vaults/" + vault + "/chunks/" + strings.ToUpper(ids.Token()),
		"/v1/vaults/NOTHEX/changes",
		"/v1/vaults/" + vault + "/keyrings/device:..",
	} {
		res := c.do("GET", path, nil)
		if res.status != http.StatusBadRequest && res.status != http.StatusNotFound {
			t.Fatalf("%s: %d", path, res.status)
		}
	}
}

func TestChunkUploadDownloadDedupAndCorruption(t *testing.T) {
	e := newEnv(t)
	c := e.enroll(e.newAccount())
	vault := c.createVault()
	data := randomBlob(1000)
	id := ids.Token()
	base := "/v1/vaults/" + vault + "/chunks/"
	if res := c.do("PUT", base+id, data); res.status != http.StatusCreated {
		t.Fatalf("put: %d %s", res.status, res.body)
	}
	if res := c.do("PUT", base+id, randomBlob(10)); res.status != http.StatusOK {
		t.Fatalf("existing chunks are immutable: %d", res.status)
	}
	if res := c.do("GET", base+id, nil); res.status != http.StatusOK || !bytes.Equal(res.body, data) {
		t.Fatalf("get: %d", res.status)
	}
	missing := c.doJSON("POST", base+"missing", map[string][]string{"ids": {id, ids.Token()}})
	if got := missing.json(t)["missing"].([]any); len(got) != 1 {
		t.Fatalf("missing: %v", got)
	}
	// Flip a byte on disk: the server refuses to serve it.
	path := filepath.Join(e.dir, "blobs", "chunks", vault, id[:2], id[2:4], id)
	stored, _ := os.ReadFile(path)
	stored[0] ^= 1
	_ = os.WriteFile(path, stored, 0o600)
	if res := c.do("GET", base+id, nil); res.status != http.StatusInternalServerError || res.code(t) != "corrupt_blob" {
		t.Fatalf("corrupt: %d %s", res.status, res.body)
	}
	if res := c.do("PUT", base+ids.Token(), randomBlob(int(config.DefaultLimits().MaxChunkBytes)+1)); res.status != http.StatusRequestEntityTooLarge {
		t.Fatalf("oversized chunk: %d", res.status)
	}
	if res := c.do("PUT", base+ids.Token(), nil); res.status != http.StatusBadRequest {
		t.Fatalf("empty chunk: %d", res.status)
	}
}

func pack(records map[string][]byte) []byte {
	var out bytes.Buffer
	for id, data := range records {
		raw, _ := hex.DecodeString(id)
		out.Write(raw)
		var n [4]byte
		binary.BigEndian.PutUint32(n[:], uint32(len(data)))
		out.Write(n[:])
		out.Write(data)
	}
	return out.Bytes()
}

func TestPackUploadAndBatchFetch(t *testing.T) {
	e := newEnv(t)
	c := e.enroll(e.newAccount())
	vault := c.createVault()
	records := map[string][]byte{}
	for i := 0; i < 5; i++ {
		records[ids.Token()] = randomBlob(100 + i)
	}
	res := c.do("POST", "/v1/vaults/"+vault+"/chunks/pack", pack(records))
	if res.status != http.StatusOK || res.json(t)["stored"].(float64) != 5 {
		t.Fatalf("pack: %d %s", res.status, res.body)
	}
	if bad := c.do("POST", "/v1/vaults/"+vault+"/chunks/pack", pack(records)[:50]); bad.status != http.StatusBadRequest {
		t.Fatalf("truncated pack: %d", bad.status)
	}
	var want []string
	for id := range records {
		want = append(want, id)
	}
	absent := ids.Token()
	fetched := c.doJSON("POST", "/v1/vaults/"+vault+"/chunks/fetch", map[string][]string{"ids": append(want, absent)})
	rest := fetched.body
	got := map[string][]byte{}
	sawMissing := false
	for len(rest) > 0 {
		id := hex.EncodeToString(rest[:32])
		size := binary.BigEndian.Uint32(rest[32:36])
		rest = rest[36:]
		if size == packMissing {
			sawMissing = id == absent
			continue
		}
		got[id] = rest[:size]
		rest = rest[size:]
	}
	if !sawMissing || len(got) != 5 {
		t.Fatalf("fetch returned %d chunks, missing marker %v", len(got), sawMissing)
	}
	for id, data := range records {
		if !bytes.Equal(got[id], data) {
			t.Fatal("fetched data differs")
		}
	}
}

type commitEntry struct {
	FileKey   string   `json:"file_key"`
	ParentRev string   `json:"parent_rev,omitempty"`
	RevID     string   `json:"rev_id"`
	ChunkRefs []string `json:"chunk_refs"`
	Blob      []byte   `json:"blob"`
}

func revision(file, parent string, chunks ...string) commitEntry {
	blob := randomBlob(64)
	return commitEntry{FileKey: file, ParentRev: parent, RevID: sum(blob), ChunkRefs: append([]string{}, chunks...), Blob: blob}
}

func TestCommitProtocol(t *testing.T) {
	e := newEnv(t)
	laptop := e.enroll(e.newAccount())
	phone := e.enroll(laptop.account)
	vault := laptop.createVault()
	chunk := ids.Token()
	laptop.do("PUT", "/v1/vaults/"+vault+"/chunks/"+chunk, randomBlob(50))
	commits := "/v1/vaults/" + vault + "/commits"

	file := ids.Token()
	create := revision(file, "", chunk)
	body, _ := json.Marshal(map[string]any{"commit_id": ids.New(), "entries": []commitEntry{create}})
	first := laptop.do("POST", commits, body)
	if first.status != http.StatusOK || first.json(t)["seq"].(float64) != 1 {
		t.Fatalf("commit: %d %s", first.status, first.body)
	}
	// Retrying the identical request (e.g. after a timeout) is safe.
	retry := laptop.do("POST", commits, body)
	if retry.status != http.StatusOK || retry.json(t)["replayed"] != true {
		t.Fatalf("retry: %d %s", retry.status, retry.body)
	}
	// Both devices edit the same base: the second gets 409 with the new head.
	laptopEdit := revision(file, create.RevID)
	if res := laptop.doJSON("POST", commits, map[string]any{"commit_id": ids.New(), "entries": []commitEntry{laptopEdit}}); res.status != http.StatusOK {
		t.Fatal(res.status)
	}
	conflict := phone.doJSON("POST", commits, map[string]any{"commit_id": ids.New(), "entries": []commitEntry{revision(file, create.RevID)}})
	if conflict.status != http.StatusConflict {
		t.Fatalf("conflict: %d", conflict.status)
	}
	heads := conflict.json(t)["conflicts"].([]any)
	if heads[0].(map[string]any)["head"] != laptopEdit.RevID {
		t.Fatalf("conflict names the current head: %v", heads)
	}
	// The server checks rev_id instead of trusting it.
	forged := revision(ids.Token(), "")
	forged.RevID = ids.Token()
	if res := phone.doJSON("POST", commits, map[string]any{"commit_id": ids.New(), "entries": []commitEntry{forged}}); res.status != http.StatusBadRequest {
		t.Fatalf("forged rev_id: %d", res.status)
	}
	missing := phone.doJSON("POST", commits, map[string]any{"commit_id": ids.New(), "entries": []commitEntry{revision(ids.Token(), "", ids.Token())}})
	if missing.status != http.StatusUnprocessableEntity || missing.code(t) != "missing_chunks" {
		t.Fatalf("missing chunks: %d %s", missing.status, missing.body)
	}
	dup := revision(ids.Token(), "")
	if res := phone.doJSON("POST", commits, map[string]any{"commit_id": ids.New(), "entries": []commitEntry{dup, dup}}); res.status != http.StatusBadRequest {
		t.Fatalf("duplicate file keys: %d", res.status)
	}

	// The other device sees both commits, in order, with intact blobs.
	feed := phone.do("GET", "/v1/vaults/"+vault+"/changes?since=0", nil)
	var parsed store.Feed
	if err := json.Unmarshal(feed.body, &parsed); err != nil {
		t.Fatal(err)
	}
	if len(parsed.Changes) != 2 || parsed.Next != 2 || parsed.More ||
		!bytes.Equal(parsed.Changes[0].Blob, create.Blob) || parsed.Changes[0].ChunkRefs[0] != chunk {
		t.Fatalf("feed: %+v", parsed)
	}
	if res := phone.do("GET", "/v1/vaults/"+vault+"/changes?since=7", nil); res.code(t) != "checkpoint_ahead" {
		t.Fatalf("rollback detection: %s", res.body)
	}
	history := phone.do("GET", "/v1/vaults/"+vault+"/files/"+file+"/revisions", nil)
	if revs := history.json(t)["revisions"].([]any); len(revs) != 2 {
		t.Fatalf("history: %v", revs)
	}
}

func TestOversizedAndMalformedBodiesAreRejected(t *testing.T) {
	e := newEnv(t, func(c *config.Config) { c.Limits.MaxCommitBytes = 4096 })
	c := e.enroll(e.newAccount())
	vault := c.createVault()
	big := revision(ids.Token(), "")
	big.Blob = randomBlob(8000)
	big.RevID = sum(big.Blob)
	if res := c.doJSON("POST", "/v1/vaults/"+vault+"/commits", map[string]any{"commit_id": ids.New(), "entries": []commitEntry{big}}); res.status != http.StatusRequestEntityTooLarge {
		t.Fatalf("too large: %d", res.status)
	}
	if res := c.do("POST", "/v1/vaults/"+vault+"/commits", []byte(`{"commit_id":`)); res.status != http.StatusBadRequest {
		t.Fatalf("malformed: %d", res.status)
	}
	if res := c.do("POST", "/v1/vaults/"+vault+"/commits", []byte(`{} {}`)); res.status != http.StatusBadRequest {
		t.Fatalf("trailing data: %d", res.status)
	}
}

func TestRateLimitsApplyPerDeviceAndToFailedAuth(t *testing.T) {
	e := newEnv(t, func(c *config.Config) { c.DeviceRate, c.DeviceBurst, c.AnonRate, c.AnonBurst = 0.001, 3, 0.001, 3 })
	c := e.enroll(e.newAccount())
	limited := false
	for i := 0; i < 6; i++ {
		if res := c.do("GET", "/v1/vaults", nil); res.status == http.StatusTooManyRequests {
			limited = true
		}
	}
	if !limited {
		t.Fatal("device rate limit not applied")
	}
	// Enrollment consumed one anonymous token; failed auth uses the rest.
	for i := 0; i < 3; i++ {
		res, _ := http.Get(e.srv.URL + "/v1/vaults")
		res.Body.Close()
	}
	res, _ := http.Get(e.srv.URL + "/v1/vaults")
	res.Body.Close()
	if res.StatusCode != http.StatusTooManyRequests || res.Header.Get("Retry-After") == "" {
		t.Fatalf("auth failures are rate limited per IP: %d", res.StatusCode)
	}
}

func TestKeyringSlotsAreReadableOnlyByTheirDevice(t *testing.T) {
	e := newEnv(t)
	laptop := e.enroll(e.newAccount())
	phone := e.enroll(laptop.account)
	vault := laptop.createVault()
	write := map[string]any{"writes": []map[string]any{
		{"slot": "device:" + laptop.device, "blob": []byte("for laptop"), "expected": 0},
		{"slot": "recovery", "blob": []byte("recovery wrap"), "expected": 0},
	}}
	if res := laptop.doJSON("POST", "/v1/vaults/"+vault+"/keyrings", write); res.status != http.StatusOK {
		t.Fatalf("write: %d %s", res.status, res.body)
	}
	if res := phone.do("GET", "/v1/vaults/"+vault+"/keyrings/device:"+laptop.device, nil); res.status != http.StatusNotFound {
		t.Fatalf("other device slot: %d", res.status)
	}
	if res := phone.do("GET", "/v1/vaults/"+vault+"/keyrings/recovery", nil); res.status != http.StatusOK {
		t.Fatalf("recovery slot: %d", res.status)
	}
	stale := laptop.doJSON("POST", "/v1/vaults/"+vault+"/keyrings", write)
	if stale.status != http.StatusConflict || stale.code(t) != "generation_mismatch" {
		t.Fatalf("stale write: %d %s", stale.status, stale.body)
	}
}

func TestPairingOverHTTP(t *testing.T) {
	e := newEnv(t)
	laptop := e.enroll(e.newAccount())
	phone := e.enroll(laptop.account)
	vault := laptop.createVault()
	created := phone.do("POST", "/v1/vaults/"+vault+"/pairings", nil)
	if created.status != http.StatusCreated {
		t.Fatalf("pairing: %d %s", created.status, created.body)
	}
	id := created.json(t)["id"].(string)
	list := laptop.do("GET", "/v1/vaults/"+vault+"/pairings", nil)
	if len(list.json(t)["pairings"].([]any)) != 1 {
		t.Fatal("pending pairing is listed")
	}
	if res := laptop.do("POST", "/v1/vaults/"+vault+"/pairings/"+id+"/claim", nil); res.status != http.StatusNoContent {
		t.Fatalf("claim: %d %s", res.status, res.body)
	}
	laptop.doJSON("POST", "/v1/vaults/"+vault+"/keyrings", map[string]any{"writes": []map[string]any{
		{"slot": "device:" + phone.device, "blob": []byte("wrapped"), "expected": 0},
	}})
	if res := laptop.do("POST", "/v1/vaults/"+vault+"/pairings/"+id+"/approve", nil); res.status != http.StatusNoContent {
		t.Fatalf("approve: %d %s", res.status, res.body)
	}
	state := phone.do("GET", "/v1/vaults/"+vault+"/pairings/"+id, nil).json(t)
	if state["state"] != "approved" {
		t.Fatalf("state: %v", state)
	}
	if res := phone.do("GET", "/v1/vaults/"+vault+"/keyrings/device:"+phone.device, nil); res.status != http.StatusOK {
		t.Fatalf("phone reads its keyring: %d", res.status)
	}
}

func TestGarbageCollectionAndFsckEndToEnd(t *testing.T) {
	e := newEnv(t)
	c := e.enroll(e.newAccount())
	vault := c.createVault()
	kept, dropped, orphan := ids.Token(), ids.Token(), ids.Token()
	for _, id := range []string{kept, dropped, orphan} {
		c.do("PUT", "/v1/vaults/"+vault+"/chunks/"+id, randomBlob(100))
	}
	file := ids.Token()
	v1 := revision(file, "", kept, dropped)
	v2 := revision(file, v1.RevID, kept)
	for _, rev := range []commitEntry{v1, v2} {
		if res := c.doJSON("POST", "/v1/vaults/"+vault+"/commits", map[string]any{"commit_id": ids.New(), "entries": []commitEntry{rev}}); res.status != http.StatusOK {
			t.Fatalf("%d %s", res.status, res.body)
		}
	}
	collector := &gc.Collector{Store: e.store, Blobs: e.blobs, Log: slog.New(slog.NewTextHandler(io.Discard, nil)),
		Retention: 24 * time.Hour, Grace: time.Hour}
	// Pass 1: v1 leaves retention (dropping the last reference to "dropped");
	// the never-committed orphan is past its grace period already.
	e.clock = e.clock.Add(48 * time.Hour)
	first, err := collector.Once(context.Background())
	if err != nil || first.Revisions != 1 || first.Chunks != 1 {
		t.Fatalf("gc pass 1: %+v %v", first, err)
	}
	// Pass 2: "dropped" has now been unreferenced for longer than the grace.
	e.clock = e.clock.Add(2 * time.Hour)
	second, err := collector.Once(context.Background())
	if err != nil || second.Chunks != 1 {
		t.Fatalf("gc pass 2: %+v %v", second, err)
	}
	for id, want := range map[string]int{kept: http.StatusOK, dropped: http.StatusNotFound, orphan: http.StatusNotFound} {
		if res := c.do("GET", "/v1/vaults/"+vault+"/chunks/"+id, nil); res.status != want {
			t.Fatalf("chunk %s: %d, want %d", ids.Brief(id), res.status, want)
		}
	}
	report, orphans, err := collector.Fsck(context.Background(), false)
	if err != nil || len(report.MissingBlobs)+len(report.CorruptBlobs)+len(orphans) != 0 || report.RefMismatches != 0 {
		t.Fatalf("fsck: %+v orphans=%v err=%v", report, orphans, err)
	}
	// A blob file without a record (crash between write and record) is found.
	stray := ids.Token()
	if err := e.blobs.Put(vault, stray, []byte("stray")); err != nil {
		t.Fatal(err)
	}
	_, orphans, _ = collector.Fsck(context.Background(), false)
	if len(orphans) != 1 || !strings.HasSuffix(orphans[0], stray) {
		t.Fatalf("orphans: %v", orphans)
	}
}

func TestErrorsNeverEchoSecrets(t *testing.T) {
	e := newEnv(t)
	account := e.newAccount()
	token, _ := e.store.IssueToken(context.Background(), account, "t", time.Hour)
	c := e.enrollWith(token)
	res := c.doJSON("POST", "/v1/enroll", map[string]string{"token": token, "name": "x", "signing_key": ids.Token(), "agreement_key": ids.Token()})
	if bytes.Contains(res.body, []byte(token)) {
		t.Fatal("error responses must not echo tokens")
	}
	_ = fmt.Sprint(res.status)
}

func TestHeavyConcurrencySemaphoreReturnsBusyWhenSaturated(t *testing.T) {
	e := newEnv(t, func(c *config.Config) { c.MaxHeavyInFlight = 1 })
	apiSrv := e.srv.Config.Handler.(*Server)
	apiSrv.heavyWait = 25 * time.Millisecond
	c := e.enroll(e.newAccount())
	vault := c.createVault()

	// Occupy the single heavy slot to simulate an in-flight large upload/commit.
	apiSrv.heavySem <- struct{}{}
	defer func() { <-apiSrv.heavySem }()

	res := c.do("PUT", "/v1/vaults/"+vault+"/chunks/"+ids.Token(), []byte("payload"))
	if res.status != http.StatusServiceUnavailable || res.code(t) != "busy" {
		t.Fatalf("expected 503 busy when heavy semaphore is saturated, got %d %s", res.status, res.body)
	}

	// GET /changes and GET /revisions must also respect heavySem.
	if res := c.do("GET", "/v1/vaults/"+vault+"/changes?since=0", nil); res.status != http.StatusServiceUnavailable || res.code(t) != "busy" {
		t.Fatalf("expected 503 busy on /changes when saturated, got %d %s", res.status, res.body)
	}
	if res := c.do("GET", "/v1/vaults/"+vault+"/files/"+ids.Token()+"/revisions", nil); res.status != http.StatusServiceUnavailable || res.code(t) != "busy" {
		t.Fatalf("expected 503 busy on /revisions when saturated, got %d %s", res.status, res.body)
	}

	// Pre-auth rejections (unknown device, clock skew, oversized Content-Length)
	// must fail BEFORE acquiring heavySem.
	unknown := c.do("PUT", "/v1/vaults/"+vault+"/chunks/"+ids.Token(), []byte("payload"), func(r *http.Request) {
		r.Header.Set(auth.HeaderDevice, ids.New())
	})
	if unknown.status != http.StatusUnauthorized {
		t.Fatalf("unknown device should fail with 401 before heavySem, got %d %s", unknown.status, unknown.body)
	}
	c.skew = -6 * time.Minute
	skewed := c.do("PUT", "/v1/vaults/"+vault+"/chunks/"+ids.Token(), []byte("payload"))
	c.skew = 0
	if skewed.status != http.StatusUnauthorized || skewed.code(t) != "clock_skew" {
		t.Fatalf("skewed device should fail with 401 clock_skew before heavySem, got %d %s", skewed.status, skewed.body)
	}
	oversized := c.do("PUT", "/v1/vaults/"+vault+"/chunks/"+ids.Token(), randomBlob(int(config.DefaultLimits().MaxChunkBytes)+1))
	if oversized.status != http.StatusRequestEntityTooLarge {
		t.Fatalf("oversized Content-Length should fail with 413 before heavySem, got %d %s", oversized.status, oversized.body)
	}
}

func TestRevokedDeviceDoesNotFillNonceCacheAndIsRateLimited(t *testing.T) {
	e := newEnv(t, func(c *config.Config) {
		c.MaxNonces = 4
		c.AnonRate = 0.001
		c.AnonBurst = 5
		c.DeviceRate = 1000
		c.DeviceBurst = 1000
	})
	laptop := e.enroll(e.newAccount())
	phone := e.enroll(laptop.account)
	if res := laptop.do("DELETE", "/v1/devices/"+phone.device, nil); res.status != http.StatusNoContent {
		t.Fatalf("revoke: %d %s", res.status, res.body)
	}

	// Phone hits 403 revoked while anon tokens remain, then 429 rate_limited.
	sawRevoked, sawLimited := false, false
	for i := 0; i < 6; i++ {
		res := phone.do("GET", "/v1/vaults", nil)
		switch res.status {
		case http.StatusForbidden:
			sawRevoked = true
		case http.StatusTooManyRequests:
			sawLimited = true
		default:
			t.Fatalf("unexpected status for revoked device: %d %s", res.status, res.body)
		}
	}
	if !sawRevoked || !sawLimited {
		t.Fatalf("expected both 403 and 429 for revoked flood, got sawRevoked=%v sawLimited=%v", sawRevoked, sawLimited)
	}

	// Verify nonce cache was NOT filled by the revoked device (use high burst to send > MaxNonces).
	e2 := newEnv(t, func(c *config.Config) {
		c.MaxNonces = 4
		c.AnonRate = 1000
		c.AnonBurst = 1000
		c.DeviceRate = 1000
		c.DeviceBurst = 1000
	})
	active := e2.enroll(e2.newAccount())
	revoked := e2.enroll(active.account)
	if res := active.do("DELETE", "/v1/devices/"+revoked.device, nil); res.status != http.StatusNoContent {
		t.Fatalf("revoke: %d %s", res.status, res.body)
	}
	// Revoked device sends 10 requests (> MaxNonces=4); none should enter nonceCache.
	for i := 0; i < 10; i++ {
		if res := revoked.do("GET", "/v1/vaults", nil); res.status != http.StatusForbidden {
			t.Fatalf("revoked request %d: %d %s", i, res.status, res.body)
		}
	}
	// Active device must still succeed (not 503 busy from full nonce cache).
	if res := active.do("GET", "/v1/vaults", nil); res.status != http.StatusOK {
		t.Fatalf("active device failed after revoked flood (nonce cache polluted?): %d %s", res.status, res.body)
	}
}

func TestIdempotentChunkReuploadRenewsGrace(t *testing.T) {
	e := newEnv(t)
	c := e.enroll(e.newAccount())
	vault := c.createVault()
	putID, packID := ids.Token(), ids.Token()
	putData, packData := randomBlob(128), randomBlob(128)

	if res := c.do("PUT", "/v1/vaults/"+vault+"/chunks/"+putID, putData); res.status != http.StatusCreated {
		t.Fatalf("initial put: %d %s", res.status, res.body)
	}
	if res := c.do("POST", "/v1/vaults/"+vault+"/chunks/pack", pack(map[string][]byte{packID: packData})); res.status != http.StatusOK {
		t.Fatalf("initial pack: %d %s", res.status, res.body)
	}

	// Advance 6 days (just inside 7-day grace) and re-upload both idempotently.
	e.clock = e.clock.Add(6 * 24 * time.Hour)
	if res := c.do("PUT", "/v1/vaults/"+vault+"/chunks/"+putID, putData); res.status != http.StatusOK {
		t.Fatalf("re-put: %d %s", res.status, res.body)
	}
	if res := c.do("POST", "/v1/vaults/"+vault+"/chunks/pack", pack(map[string][]byte{packID: packData})); res.status != http.StatusOK || res.json(t)["existing"].(float64) != 1 {
		t.Fatalf("re-pack: %d %s", res.status, res.body)
	}

	// Advance 2 more days (8 days since original upload, 2 days since re-upload).
	e.clock = e.clock.Add(2 * 24 * time.Hour)
	collector := &gc.Collector{Store: e.store, Blobs: e.blobs, Log: slog.New(slog.NewTextHandler(io.Discard, nil)),
		Retention: 24 * time.Hour, Grace: 7 * 24 * time.Hour}
	res, err := collector.Once(context.Background())
	if err != nil || res.Chunks != 0 {
		t.Fatalf("re-uploaded chunks must survive GC: %+v err=%v", res, err)
	}
}

func TestKeyringsBatchExceedingOld224KiBLimitAccepted(t *testing.T) {
	e := newEnv(t)
	account := e.newAccount()
	primary := e.enroll(account)
	vault := primary.createVault()
	// 6 full-size 64 KiB keyrings -> ~524 KiB base64 JSON (> old buggy 224 KiB cap).
	writes := []map[string]any{
		{"slot": "recovery", "blob": randomBlob(64 << 10), "expected": 0},
		{"slot": "passphrase", "blob": randomBlob(64 << 10), "expected": 0},
		{"slot": "device:" + primary.device, "blob": randomBlob(64 << 10), "expected": 0},
	}
	for i := 0; i < 3; i++ {
		d := e.enroll(account)
		writes = append(writes, map[string]any{"slot": "device:" + d.device, "blob": randomBlob(64 << 10), "expected": 0})
	}
	res := primary.doJSON("POST", "/v1/vaults/"+vault+"/keyrings", map[string]any{"writes": writes})
	if res.status != http.StatusOK {
		t.Fatalf("large valid keyring batch should be accepted, got %d %s", res.status, res.body)
	}
}

func TestCommitDuplicateRevIDReturnsBadRequest(t *testing.T) {
	e := newEnv(t)
	c := e.enroll(e.newAccount())
	vault := c.createVault()
	blob := randomBlob(64)
	revID := sum(blob)
	e1 := commitEntry{FileKey: ids.Token(), RevID: revID, Blob: blob}
	e2 := commitEntry{FileKey: ids.Token(), RevID: revID, Blob: blob}
	res := c.doJSON("POST", "/v1/vaults/"+vault+"/commits", map[string]any{
		"commit_id": ids.New(),
		"entries":   []commitEntry{e1, e2},
	})
	if res.status != http.StatusBadRequest || res.code(t) != "bad_request" {
		t.Fatalf("duplicate rev_id in commit should return 400 bad_request, got %d %s", res.status, res.body)
	}
}

func TestClientIPCoalescesMultipleXFFHeaders(t *testing.T) {
	e := newEnv(t, func(c *config.Config) {
		c.TrustedProxies = []netip.Prefix{netip.MustParsePrefix("127.0.0.0/8")}
	})
	apiSrv := e.srv.Config.Handler.(*Server)
	req := httptest.NewRequest("GET", "/v1/info", nil)
	req.RemoteAddr = "127.0.0.1:54321"
	req.Header.Add("X-Forwarded-For", "198.51.100.1")
	req.Header.Add("X-Forwarded-For", "203.0.113.9")
	if got := apiSrv.clientIP(req); got != "203.0.113.9" {
		t.Fatalf("clientIP = %q, want 203.0.113.9 (right-most across all XFF headers)", got)
	}
}

func TestChunkedBodyRejectedOnNoBodyRoutes(t *testing.T) {
	e := newEnv(t)
	c := e.enroll(e.newAccount())

	// Public maxBody==0 route with chunked non-empty body (ContentLength == -1).
	req, err := http.NewRequest("GET", e.srv.URL+"/healthz", io.NopCloser(strings.NewReader("unexpected")))
	if err != nil {
		t.Fatal(err)
	}
	req.ContentLength = -1
	res, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	res.Body.Close()
	if res.StatusCode != http.StatusRequestEntityTooLarge {
		t.Fatalf("chunked body on /healthz: got %d, want 413", res.StatusCode)
	}

	// Authenticated maxBody==0 route with chunked non-empty body.
	authRes := c.do("GET", "/v1/vaults", nil, func(r *http.Request) {
		r.Body = io.NopCloser(strings.NewReader("unexpected"))
		r.ContentLength = -1
	})
	if authRes.status != http.StatusRequestEntityTooLarge {
		t.Fatalf("chunked body on /v1/vaults: got %d %s, want 413", authRes.status, authRes.body)
	}

	// Empty chunked body on /healthz is still accepted.
	emptyReq, err := http.NewRequest("GET", e.srv.URL+"/healthz", io.NopCloser(strings.NewReader("")))
	if err != nil {
		t.Fatal(err)
	}
	emptyReq.ContentLength = -1
	emptyRes, err := http.DefaultClient.Do(emptyReq)
	if err != nil {
		t.Fatal(err)
	}
	emptyRes.Body.Close()
	if emptyRes.StatusCode != http.StatusOK {
		t.Fatalf("empty chunked body on /healthz: got %d, want 200", emptyRes.StatusCode)
	}
}
