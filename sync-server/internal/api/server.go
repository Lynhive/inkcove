// Package api implements the HTTP protocol (DESIGN.md §9).
//
// Every route declares its body limit and whether it requires a signed
// device. The middleware reads the bounded body, verifies the signature over
// it, enforces rate limits and checks the device is active before a handler
// runs. Handlers then authorize the device for the vault they touch.
package api

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"io"
	"log/slog"
	"net"
	"net/http"
	"net/netip"
	"strconv"
	"strings"
	"time"

	"mochi/sync-server/internal/auth"
	"mochi/sync-server/internal/blobstore"
	"mochi/sync-server/internal/config"
	"mochi/sync-server/internal/metrics"
	"mochi/sync-server/internal/store"
)

const ProtocolVersion = 1

// Version is set at build time.
var Version = "dev"

type Server struct {
	cfg       config.Config
	store     *store.Store
	blobs     *blobstore.Store
	verifier  *auth.Verifier
	metrics   *metrics.Registry
	log       *slog.Logger
	devices   *limiter
	anon      *limiter
	heavySem  chan struct{}
	heavyWait time.Duration
	now       func() time.Time
	mux       *http.ServeMux
}

func New(cfg config.Config, st *store.Store, blobs *blobstore.Store, reg *metrics.Registry, log *slog.Logger) *Server {
	heavyCap := cfg.MaxHeavyInFlight
	if heavyCap <= 0 {
		heavyCap = 8
	}
	s := &Server{
		cfg: cfg, store: st, blobs: blobs, metrics: reg, log: log, now: st.Now,
		verifier:  auth.NewVerifier(st.Now, cfg.MaxNonces),
		devices:   newLimiter(cfg.DeviceRate, cfg.DeviceBurst, st.Now),
		anon:      newLimiter(cfg.AnonRate, cfg.AnonBurst, st.Now),
		heavySem:  make(chan struct{}, heavyCap),
		heavyWait: 15 * time.Second,
		mux:       http.NewServeMux(),
	}
	s.routes()
	return s
}

func (s *Server) ServeHTTP(w http.ResponseWriter, r *http.Request) { s.mux.ServeHTTP(w, r) }

type access int

const (
	public access = iota // no signature, per-IP rate limited
	enroll               // signed by the key being enrolled
	device               // signed by an active enrolled device
)

type request struct {
	*http.Request
	body   []byte
	device store.Device // set for device routes
	id     string
}

type handler func(w http.ResponseWriter, r *request) error

func (s *Server) routes() {
	l := s.cfg.Limits
	small := int64(64 << 10)
	maxKeyringBase64 := ((l.MaxKeyringBytes + 2) / 3) * 4
	maxKeyringsBody := int64(80)*(maxKeyringBase64+512) + small
	s.handle("GET /healthz", public, 0, s.health)
	s.handle("GET /readyz", public, 0, s.ready)
	s.handle("GET /v1/info", public, 0, s.info)
	s.handle("POST /v1/enroll", enroll, small, s.enroll)
	s.handle("GET /v1/devices", device, 0, s.listDevices)
	s.handle("DELETE /v1/devices/{device}", device, 0, s.revokeDevice)
	s.handle("POST /v1/devices/tokens", device, small, s.issueToken)
	s.handle("GET /v1/vaults", device, 0, s.listVaults)
	s.handle("POST /v1/vaults", device, small, s.createVault)
	s.handle("GET /v1/vaults/{vault}/keyrings", device, 0, s.vault(s.listKeyrings))
	s.handle("GET /v1/vaults/{vault}/keyrings/{slot}", device, 0, s.vault(s.getKeyring))
	s.handleHeavy("POST /v1/vaults/{vault}/keyrings", device, maxKeyringsBody, s.vault(s.writeKeyrings))
	s.handle("POST /v1/vaults/{vault}/pairings", device, small, s.vault(s.createPairing))
	s.handle("GET /v1/vaults/{vault}/pairings", device, 0, s.vault(s.listPairings))
	s.handle("GET /v1/vaults/{vault}/pairings/{id}", device, 0, s.vault(s.getPairing))
	s.handle("POST /v1/vaults/{vault}/pairings/{id}/{action}", device, small, s.vault(s.advancePairing))
	s.handle("POST /v1/vaults/{vault}/chunks/missing", device, int64(l.MaxBatchIDs)*80+small, s.vault(s.missingChunks))
	s.handleHeavy("POST /v1/vaults/{vault}/chunks/fetch", device, int64(l.MaxBatchIDs)*80+small, s.vault(s.fetchChunks))
	s.handleHeavy("POST /v1/vaults/{vault}/chunks/pack", device, l.MaxPackBytes, s.vault(s.packChunks))
	s.handleHeavy("PUT /v1/vaults/{vault}/chunks/{id}", device, l.MaxChunkBytes, s.vault(s.putChunk))
	s.handle("GET /v1/vaults/{vault}/chunks/{id}", device, 0, s.vault(s.getChunk))
	s.handleHeavy("POST /v1/vaults/{vault}/commits", device, l.MaxCommitBytes, s.vault(s.commit))
	s.handleHeavy("GET /v1/vaults/{vault}/changes", device, 0, s.vault(s.changes))
	s.handleHeavy("GET /v1/vaults/{vault}/files/{file}/revisions", device, 0, s.vault(s.history))
}

func newRequestID() string {
	var b [8]byte
	_, _ = rand.Read(b[:])
	return hex.EncodeToString(b[:])
}

type statusWriter struct {
	http.ResponseWriter
	status int
}

func (w *statusWriter) WriteHeader(code int) {
	if w.status == 0 {
		w.status = code
	}
	w.ResponseWriter.WriteHeader(code)
}

func (w *statusWriter) Write(b []byte) (int, error) {
	if w.status == 0 {
		w.status = http.StatusOK
	}
	return w.ResponseWriter.Write(b)
}

func (s *Server) handle(pattern string, mode access, maxBody int64, h handler) {
	s.handleRoute(pattern, mode, maxBody, false, h)
}

func (s *Server) handleHeavy(pattern string, mode access, maxBody int64, h handler) {
	s.handleRoute(pattern, mode, maxBody, true, h)
}

func (s *Server) handleRoute(pattern string, mode access, maxBody int64, heavy bool, h handler) {
	route := pattern
	s.mux.HandleFunc(pattern, func(rw http.ResponseWriter, hr *http.Request) {
		start := time.Now()
		w := &statusWriter{ResponseWriter: rw}
		r := &request{Request: hr, id: newRequestID()}
		w.Header().Set("Inkcove-Request-Id", r.id)
		w.Header().Set("Mochi-Request-Id", r.id) // Existing clients and log integrations.
		w.Header().Set("Cache-Control", "no-store")
		w.Header().Set("X-Content-Type-Options", "nosniff")
		release, err := s.prepare(w, r, mode, maxBody, heavy)
		if release != nil {
			defer release()
		}
		if err == nil {
			err = h(w, r)
		}
		if err != nil {
			s.writeError(w, r, err)
		}
		elapsed := time.Since(start)
		s.metrics.ObserveRequest(route, w.status, elapsed)
		level := slog.LevelDebug
		if w.status >= 500 {
			level = slog.LevelError
		} else if elapsed > 2*time.Second {
			level = slog.LevelWarn
		}
		s.log.Log(hr.Context(), level, "request",
			"id", r.id, "route", route, "status", w.status, "ms", elapsed.Milliseconds(),
			"device", briefDevice(r.device.ID), "bytes_in", len(r.body))
	})
}

func briefDevice(id string) string {
	if len(id) > 8 {
		return id[:8]
	}
	return id
}

func (s *Server) acquireHeavy(ctx context.Context) (func(), error) {
	select {
	case s.heavySem <- struct{}{}:
		return func() { <-s.heavySem }, nil
	default:
	}
	timer := time.NewTimer(s.heavyWait)
	defer timer.Stop()
	select {
	case s.heavySem <- struct{}{}:
		return func() { <-s.heavySem }, nil
	case <-ctx.Done():
		return nil, ctx.Err()
	case <-timer.C:
		return nil, apiError(http.StatusServiceUnavailable, "busy", "server is busy, retry later")
	}
}

// prepare runs the per-route checks before the handler.
func (s *Server) prepare(w http.ResponseWriter, r *request, mode access, maxBody int64, heavy bool) (func(), error) {
	if v := r.Header.Get(auth.HeaderProtocol); v != "" && v != strconv.Itoa(ProtocolVersion) {
		return nil, apiError(http.StatusBadRequest, "unsupported_protocol", "this server speaks protocol 1")
	}
	ip := s.clientIP(r.Request)
	if mode == public || mode == enroll {
		if !s.anon.allow(ip) {
			return nil, rateLimited(s.anon.retryAfter(ip))
		}
	} else if s.anon.exhausted(ip) {
		// Repeated authentication failures from this address.
		return nil, rateLimited(s.anon.retryAfter(ip))
	}
	var signed auth.Signed
	var dev store.Device
	if mode != public {
		var err error
		signed, err = auth.Parse(r.Header.Get)
		if err != nil {
			if mode == device {
				s.anon.allow(ip)
			}
			return nil, authError(err, s.now())
		}
		if mode == enroll {
			if signed.Device != auth.EnrollDevice {
				return nil, authError(auth.ErrMalformed, s.now())
			}
			if err := s.verifier.CheckTimestamp(signed.Timestamp); err != nil {
				return nil, authError(err, s.now())
			}
		} else {
			if signed.Device == auth.EnrollDevice {
				s.anon.allow(ip)
				return nil, authError(auth.ErrMalformed, s.now())
			}
			dev, err = s.store.Device(r.Context(), signed.Device)
			if errors.Is(err, store.ErrNotFound) {
				s.anon.allow(ip)
				return nil, authError(auth.ErrSignature, s.now())
			}
			if err != nil {
				return nil, err
			}
			// Reject revoked/disabled devices before acquiring heavySem, reading
			// large bodies, or inserting into the global nonce cache.
			if dev.Revoked || dev.AccountDisabled {
				if !s.anon.allow(ip) {
					return nil, rateLimited(s.anon.retryAfter(ip))
				}
				if !s.devices.allow(dev.ID) {
					return nil, rateLimited(s.devices.retryAfter(dev.ID))
				}
				return nil, apiError(http.StatusForbidden, "revoked", "this device has been revoked")
			}
			if err := s.verifier.CheckTimestamp(signed.Timestamp); err != nil {
				s.anon.allow(ip)
				return nil, authError(err, s.now())
			}
			if !s.devices.allow(dev.ID) {
				return nil, rateLimited(s.devices.retryAfter(dev.ID))
			}
		}
	}
	if maxBody > 0 {
		if r.ContentLength > maxBody {
			if mode == device {
				s.anon.allow(ip)
			}
			return nil, apiError(http.StatusRequestEntityTooLarge, "too_large", "request body exceeds the limit")
		}
	} else {
		if r.ContentLength > 0 {
			if mode == device {
				s.anon.allow(ip)
			}
			return nil, apiError(http.StatusRequestEntityTooLarge, "too_large", "this endpoint takes no body")
		}
		if r.Body != nil && r.Body != http.NoBody && r.ContentLength != 0 {
			var probe [1]byte
			n, err := io.ReadAtLeast(r.Body, probe[:], 1)
			if n > 0 {
				if mode == device {
					s.anon.allow(ip)
				}
				return nil, apiError(http.StatusRequestEntityTooLarge, "too_large", "this endpoint takes no body")
			}
			if err != nil && !errors.Is(err, io.EOF) {
				if mode == device {
					s.anon.allow(ip)
				}
				return nil, apiError(http.StatusBadRequest, "bad_body", "could not read request body")
			}
		}
	}
	var release func()
	if heavy {
		var err error
		release, err = s.acquireHeavy(r.Context())
		if err != nil {
			return nil, err
		}
	}
	if maxBody > 0 {
		body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, maxBody))
		var tooLarge *http.MaxBytesError
		if errors.As(err, &tooLarge) {
			if mode == device {
				s.anon.allow(ip)
			}
			return release, apiError(http.StatusRequestEntityTooLarge, "too_large", "request body exceeds the limit")
		}
		if err != nil {
			if mode == device {
				s.anon.allow(ip)
			}
			return release, apiError(http.StatusBadRequest, "bad_body", "could not read request body")
		}
		r.body = body
	}
	if mode == public {
		return release, nil
	}
	if mode == enroll {
		// The signature is checked against the key in the body by the handler.
		r.Request = r.WithContext(context.WithValue(r.Context(), signedKey{}, signed))
		return release, nil
	}
	key, _ := hex.DecodeString(dev.SigningKey)
	if err := s.verifier.Verify(signed, key, r.Method, r.URL.EscapedPath(), r.URL.RawQuery, r.body); err != nil {
		s.anon.allow(ip)
		return release, authError(err, s.now())
	}
	if s.now().Unix()-dev.LastSeen > 300 {
		if err := s.store.TouchDevice(r.Context(), dev.ID); err != nil {
			s.log.Warn("touch device", "err", err)
		}
	}
	r.device = dev
	return release, nil
}

type signedKey struct{}

// vault authorizes the device for the {vault} in the path.
func (s *Server) vault(h handler) handler {
	return func(w http.ResponseWriter, r *request) error {
		id := r.PathValue("vault")
		if !validShort(id) {
			return apiError(http.StatusBadRequest, "bad_id", "invalid vault id")
		}
		if err := s.store.VaultOwned(r.Context(), r.device.AccountID, id); err != nil {
			return err
		}
		return h(w, r)
	}
}

// clientIP uses X-Forwarded-For only when the peer is a trusted proxy.
func (s *Server) clientIP(r *http.Request) string {
	host, _, err := net.SplitHostPort(r.RemoteAddr)
	if err != nil {
		host = r.RemoteAddr
	}
	peer, err := netip.ParseAddr(host)
	if err != nil {
		return host
	}
	trusted := false
	for _, prefix := range s.cfg.TrustedProxies {
		if prefix.Contains(peer.Unmap()) {
			trusted = true
			break
		}
	}
	if !trusted {
		return peer.Unmap().String()
	}
	headers := r.Header.Values("X-Forwarded-For")
	// The right-most entry across all X-Forwarded-For headers was appended by our proxy.
	for h := len(headers) - 1; h >= 0; h-- {
		forwarded := strings.Split(headers[h], ",")
		for i := len(forwarded) - 1; i >= 0; i-- {
			if addr, err := netip.ParseAddr(strings.TrimSpace(forwarded[i])); err == nil {
				return addr.Unmap().String()
			}
		}
	}
	return peer.Unmap().String()
}

// ---- Responses and errors ----

type httpError struct {
	status  int
	code    string
	message string
	extra   map[string]any
	header  map[string]string
}

func (e *httpError) Error() string { return e.message }

func apiError(status int, code, message string) *httpError {
	return &httpError{status: status, code: code, message: message}
}

func rateLimited(after time.Duration) *httpError {
	e := apiError(http.StatusTooManyRequests, "rate_limited", "too many requests")
	seconds := int(after/time.Second) + 1
	e.header = map[string]string{"Retry-After": strconv.Itoa(seconds)}
	return e
}

func authError(err error, now time.Time) *httpError {
	switch {
	case errors.Is(err, auth.ErrClock):
		e := apiError(http.StatusUnauthorized, "clock_skew", err.Error())
		e.extra = map[string]any{"server_time": now.Unix()}
		return e
	case errors.Is(err, auth.ErrOverload):
		return apiError(http.StatusServiceUnavailable, "busy", "server is busy, retry later")
	case errors.Is(err, auth.ErrReplay):
		return apiError(http.StatusUnauthorized, "replay", err.Error())
	default:
		return apiError(http.StatusUnauthorized, "unauthorized", "request authentication failed")
	}
}

func (s *Server) writeError(w http.ResponseWriter, r *request, err error) {
	var he *httpError
	var conflict *store.ConflictError
	var missing *store.MissingChunksError
	var generation *store.GenerationError
	switch {
	case errors.As(err, &he):
	case errors.As(err, &conflict):
		he = apiError(http.StatusConflict, "conflict", conflict.Error())
		he.extra = map[string]any{"conflicts": conflict.Conflicts}
		s.metrics.Add("mochi_sync_commit_conflicts_total", "Commits rejected by compare-and-swap.", 1)
	case errors.As(err, &missing):
		he = apiError(http.StatusUnprocessableEntity, "missing_chunks", missing.Error())
		he.extra = map[string]any{"missing": missing.IDs}
	case errors.As(err, &generation):
		he = apiError(http.StatusConflict, "generation_mismatch", generation.Error())
		he.extra = map[string]any{"current": generation.Current}
	case errors.Is(err, store.ErrNotFound):
		he = apiError(http.StatusNotFound, "not_found", "not found")
	case errors.Is(err, store.ErrExists):
		he = apiError(http.StatusConflict, "exists", err.Error())
	case errors.Is(err, store.ErrQuota):
		he = apiError(http.StatusInsufficientStorage, "quota_exceeded", err.Error())
	case errors.Is(err, store.ErrInvalidToken):
		he = apiError(http.StatusUnauthorized, "invalid_token", err.Error())
	case errors.Is(err, store.ErrCommitIDReused):
		he = apiError(http.StatusConflict, "commit_id_reused", err.Error())
	case errors.Is(err, store.ErrCheckpointAhead):
		he = apiError(http.StatusConflict, "checkpoint_ahead", err.Error())
	case errors.Is(err, store.ErrTooMany):
		he = apiError(http.StatusTooManyRequests, "too_many", err.Error())
	case errors.Is(err, store.ErrInvalid):
		he = apiError(http.StatusUnprocessableEntity, "invalid", err.Error())
	case errors.Is(err, blobstore.ErrCorrupt):
		s.metrics.Add("mochi_sync_corrupt_blobs_total", "Blobs that failed their integrity check on read.", 1)
		s.log.Error("corrupt blob", "id", r.id, "route", r.Pattern)
		he = apiError(http.StatusInternalServerError, "corrupt_blob", "stored data failed its integrity check")
	case errors.Is(err, context.Canceled):
		he = apiError(499, "canceled", "request canceled")
	default:
		s.log.Error("internal error", "id", r.id, "route", r.Pattern, "err", err)
		he = apiError(http.StatusInternalServerError, "internal", "internal server error")
	}
	for k, v := range he.header {
		w.Header().Set(k, v)
	}
	body := map[string]any{"error": map[string]any{"code": he.code, "message": he.message, "request_id": r.id}}
	for k, v := range he.extra {
		body[k] = v
	}
	writeJSON(w, he.status, body)
}

func writeJSON(w http.ResponseWriter, status int, value any) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(value)
}

// decode parses a JSON body, rejecting trailing data.
func decode(r *request, into any) error {
	dec := json.NewDecoder(strings.NewReader(string(r.body)))
	if err := dec.Decode(into); err != nil {
		return apiError(http.StatusBadRequest, "bad_json", "request body is not valid JSON for this endpoint")
	}
	if dec.More() {
		return apiError(http.StatusBadRequest, "bad_json", "unexpected data after the JSON body")
	}
	return nil
}
