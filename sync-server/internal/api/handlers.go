package api

import (
	"bytes"
	"crypto/ed25519"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"net/http"
	"strconv"
	"time"
	"unicode"
	"unicode/utf8"

	"mochi/sync-server/internal/auth"
	"mochi/sync-server/internal/blobstore"
	"mochi/sync-server/internal/ids"
	"mochi/sync-server/internal/store"
)

func validShort(s string) bool { return ids.Short(s) }
func validLong(s string) bool  { return ids.Long(s) }

func badRequest(message string) error {
	return apiError(http.StatusBadRequest, "bad_request", message)
}

// ---- Health and info ----

func (s *Server) health(w http.ResponseWriter, _ *request) error {
	writeJSON(w, http.StatusOK, map[string]string{"status": "ok"})
	return nil
}

func (s *Server) ready(w http.ResponseWriter, r *request) error {
	if err := s.store.Ping(r.Context()); err != nil {
		writeJSON(w, http.StatusServiceUnavailable, map[string]string{"status": "unavailable"})
		return nil
	}
	writeJSON(w, http.StatusOK, map[string]string{"status": "ready"})
	return nil
}

func (s *Server) info(w http.ResponseWriter, _ *request) error {
	writeJSON(w, http.StatusOK, map[string]any{
		"name":        "inkcove-sync-server",
		"version":     Version,
		"protocols":   []int{ProtocolVersion},
		"server_time": s.now().Unix(),
		"limits":      s.cfg.Limits,
	})
	return nil
}

// ---- Enrollment and devices ----

func validDeviceName(name string) bool {
	if name == "" || len(name) > 100 || !utf8.ValidString(name) {
		return false
	}
	for _, r := range name {
		if unicode.IsControl(r) {
			return false
		}
	}
	return true
}

func decodeKey(text string) ([]byte, bool) {
	if !validLong(text) {
		return nil, false
	}
	key, _ := hex.DecodeString(text)
	if bytes.Equal(key, make([]byte, 32)) {
		return nil, false
	}
	return key, true
}

func (s *Server) enroll(w http.ResponseWriter, r *request) error {
	var body struct {
		Token        string `json:"token"`
		Name         string `json:"name"`
		SigningKey   string `json:"signing_key"`
		AgreementKey string `json:"agreement_key"`
	}
	if err := decode(r, &body); err != nil {
		return err
	}
	signing, okSigning := decodeKey(body.SigningKey)
	_, okAgreement := decodeKey(body.AgreementKey)
	if !validLong(body.Token) || !validDeviceName(body.Name) || !okSigning || !okAgreement {
		return badRequest("token, name or keys are malformed")
	}
	// Proof of possession: the enrollment request is signed by the key it registers.
	signed := r.Context().Value(signedKey{}).(auth.Signed)
	if err := s.verifier.Verify(signed, ed25519.PublicKey(signing), r.Method, r.URL.EscapedPath(), r.URL.RawQuery, r.body); err != nil {
		return authError(err, s.now())
	}
	dev, err := s.store.Enroll(r.Context(), body.Token, body.Name, body.SigningKey, body.AgreementKey)
	if err != nil {
		return err
	}
	s.log.Info("device enrolled", "device", ids.Brief(dev.ID), "account", ids.Brief(dev.AccountID))
	writeJSON(w, http.StatusCreated, map[string]string{"device_id": dev.ID, "account_id": dev.AccountID})
	return nil
}

func (s *Server) listDevices(w http.ResponseWriter, r *request) error {
	devices, err := s.store.Devices(r.Context(), r.device.AccountID)
	if err != nil {
		return err
	}
	if devices == nil {
		devices = []store.Device{}
	}
	writeJSON(w, http.StatusOK, map[string]any{"devices": devices, "self": r.device.ID})
	return nil
}

func (s *Server) revokeDevice(w http.ResponseWriter, r *request) error {
	target := r.PathValue("device")
	if !validShort(target) {
		return badRequest("invalid device id")
	}
	if err := s.store.RevokeDevice(r.Context(), r.device.AccountID, target, r.device.ID); err != nil {
		return err
	}
	s.log.Info("device revoked", "device", ids.Brief(target), "by", ids.Brief(r.device.ID))
	w.WriteHeader(http.StatusNoContent)
	return nil
}

func (s *Server) issueToken(w http.ResponseWriter, r *request) error {
	var body struct {
		TTLSeconds int64 `json:"ttl_seconds"`
	}
	if err := decode(r, &body); err != nil {
		return err
	}
	ttl := time.Duration(body.TTLSeconds) * time.Second
	if ttl <= 0 {
		ttl = time.Hour
	}
	if ttl > s.cfg.MaxTokenTTL {
		ttl = s.cfg.MaxTokenTTL
	}
	token, err := s.store.IssueToken(r.Context(), r.device.AccountID, r.device.ID, ttl)
	if err != nil {
		return err
	}
	writeJSON(w, http.StatusCreated, map[string]any{"token": token, "expires": s.now().Add(ttl).Unix()})
	return nil
}

// ---- Vaults and keyrings ----

func (s *Server) listVaults(w http.ResponseWriter, r *request) error {
	vaults, err := s.store.Vaults(r.Context(), r.device.AccountID)
	if err != nil {
		return err
	}
	if vaults == nil {
		vaults = []store.Vault{}
	}
	writeJSON(w, http.StatusOK, map[string]any{"vaults": vaults})
	return nil
}

func (s *Server) createVault(w http.ResponseWriter, r *request) error {
	var body struct {
		VaultID string `json:"vault_id"`
	}
	if err := decode(r, &body); err != nil {
		return err
	}
	if !validShort(body.VaultID) {
		return badRequest("invalid vault id")
	}
	vault, err := s.store.CreateVault(r.Context(), r.device.AccountID, body.VaultID, r.device.ID)
	if errors.Is(err, store.ErrVaultLimit) {
		return apiError(http.StatusUnprocessableEntity, "too_many", "vault limit reached")
	}
	if err != nil {
		return err
	}
	writeJSON(w, http.StatusCreated, vault)
	return nil
}

func (s *Server) listKeyrings(w http.ResponseWriter, r *request) error {
	slots, err := s.store.KeyringSlots(r.Context(), r.PathValue("vault"))
	if err != nil {
		return err
	}
	if slots == nil {
		slots = []store.Keyring{}
	}
	writeJSON(w, http.StatusOK, map[string]any{"slots": slots})
	return nil
}

func (s *Server) getKeyring(w http.ResponseWriter, r *request) error {
	slot := r.PathValue("slot")
	if !store.ValidSlot(slot) {
		return badRequest("invalid keyring slot")
	}
	// A device may read only its own device slot; recovery and passphrase
	// slots are readable by any device of the account (they are useless
	// without the recovery key or passphrase).
	if id, ok := cutPrefix(slot, "device:"); ok && id != r.device.ID {
		return store.ErrNotFound
	}
	keyring, err := s.store.Keyring(r.Context(), r.PathValue("vault"), slot)
	if err != nil {
		return err
	}
	writeJSON(w, http.StatusOK, keyring)
	return nil
}

func cutPrefix(s, prefix string) (string, bool) {
	if len(s) >= len(prefix) && s[:len(prefix)] == prefix {
		return s[len(prefix):], true
	}
	return s, false
}

func (s *Server) writeKeyrings(w http.ResponseWriter, r *request) error {
	var body struct {
		Writes []struct {
			Slot     string  `json:"slot"`
			Blob     *[]byte `json:"blob"`
			Expected int64   `json:"expected"`
		} `json:"writes"`
	}
	if err := decode(r, &body); err != nil {
		return err
	}
	if len(body.Writes) == 0 || len(body.Writes) > 80 {
		return badRequest("between 1 and 80 keyring writes are allowed")
	}
	seen := map[string]bool{}
	writes := make([]store.KeyringWrite, 0, len(body.Writes))
	for _, item := range body.Writes {
		if !store.ValidSlot(item.Slot) || seen[item.Slot] || item.Expected < 0 {
			return badRequest("invalid or duplicate keyring slot")
		}
		seen[item.Slot] = true
		write := store.KeyringWrite{Slot: item.Slot, Expected: item.Expected}
		if item.Blob != nil {
			if len(*item.Blob) == 0 || int64(len(*item.Blob)) > s.cfg.Limits.MaxKeyringBytes {
				return badRequest("keyring blob size is out of range")
			}
			write.Blob = *item.Blob
		}
		writes = append(writes, write)
	}
	generations, err := s.store.WriteKeyrings(r.Context(), r.device.AccountID, r.PathValue("vault"), r.device.ID, writes)
	if err != nil {
		return err
	}
	writeJSON(w, http.StatusOK, map[string]any{"generations": generations})
	return nil
}

// ---- Pairing ----

func (s *Server) createPairing(w http.ResponseWriter, r *request) error {
	id, err := s.store.CreatePairing(r.Context(), r.PathValue("vault"), r.device.ID, s.cfg.PairingTTL)
	if err != nil {
		return err
	}
	pairing, err := s.store.Pairing(r.Context(), r.PathValue("vault"), id)
	if err != nil {
		return err
	}
	writeJSON(w, http.StatusCreated, pairing)
	return nil
}

func (s *Server) listPairings(w http.ResponseWriter, r *request) error {
	pairings, err := s.store.OpenPairings(r.Context(), r.PathValue("vault"))
	if err != nil {
		return err
	}
	writeJSON(w, http.StatusOK, map[string]any{"pairings": pairings})
	return nil
}

func (s *Server) getPairing(w http.ResponseWriter, r *request) error {
	id := r.PathValue("id")
	if !validShort(id) {
		return badRequest("invalid pairing id")
	}
	pairing, err := s.store.Pairing(r.Context(), r.PathValue("vault"), id)
	if err != nil {
		return err
	}
	writeJSON(w, http.StatusOK, pairing)
	return nil
}

func (s *Server) advancePairing(w http.ResponseWriter, r *request) error {
	id := r.PathValue("id")
	if !validShort(id) {
		return badRequest("invalid pairing id")
	}
	next := map[string]string{
		"claim":   store.PairingClaimed,
		"approve": store.PairingApproved,
		"reject":  store.PairingRejected,
	}[r.PathValue("action")]
	if next == "" {
		return store.ErrNotFound
	}
	if err := s.store.AdvancePairing(r.Context(), r.PathValue("vault"), id, r.device.ID, next); err != nil {
		return err
	}
	w.WriteHeader(http.StatusNoContent)
	return nil
}

// ---- Chunks ----

func (s *Server) decodeIDs(r *request) ([]string, error) {
	var body struct {
		IDs []string `json:"ids"`
	}
	if err := decode(r, &body); err != nil {
		return nil, err
	}
	if len(body.IDs) > s.cfg.Limits.MaxBatchIDs {
		return nil, badRequest("too many ids")
	}
	for _, id := range body.IDs {
		if !validLong(id) {
			return nil, badRequest("invalid chunk id")
		}
	}
	return body.IDs, nil
}

func (s *Server) missingChunks(w http.ResponseWriter, r *request) error {
	chunkIDs, err := s.decodeIDs(r)
	if err != nil {
		return err
	}
	missing, err := s.store.MissingChunks(r.Context(), r.PathValue("vault"), chunkIDs)
	if err != nil {
		return err
	}
	writeJSON(w, http.StatusOK, map[string]any{"missing": missing})
	return nil
}

// storeChunk stores one chunk unless the vault already has it. The blob lock
// makes check, write and record atomic with respect to other uploads and GC.
func (s *Server) storeChunk(r *request, vault, id string, data []byte) (bool, error) {
	unlock := s.blobs.Lock(vault, id)
	defer unlock()
	if info, err := s.store.Chunk(r.Context(), vault, id); err == nil {
		if info.Refs > 0 {
			return false, nil
		}
		exists, err := s.store.RenewChunkGrace(r.Context(), vault, id)
		if err != nil {
			return false, err
		}
		if exists {
			return false, nil
		}
	} else if !errors.Is(err, store.ErrNotFound) {
		return false, err
	}
	digest := blobstore.Digest(data)
	if err := s.blobs.Put(vault, id, data); err != nil {
		return false, err
	}
	created, err := s.store.RecordChunk(r.Context(), r.device.AccountID, vault, id, int64(len(data)), digest)
	if err != nil {
		_ = s.blobs.Delete(vault, id)
		return false, err
	}
	if created {
		s.metrics.Add("mochi_sync_chunk_bytes_in_total", "Bytes of newly stored chunks.", float64(len(data)))
	}
	return created, nil
}

func (s *Server) putChunk(w http.ResponseWriter, r *request) error {
	id := r.PathValue("id")
	if !validLong(id) {
		return badRequest("invalid chunk id")
	}
	if len(r.body) == 0 {
		return badRequest("empty chunk")
	}
	created, err := s.storeChunk(r, r.PathValue("vault"), id, r.body)
	if err != nil {
		return err
	}
	status := http.StatusOK
	if created {
		status = http.StatusCreated
	}
	writeJSON(w, status, map[string]bool{"created": created})
	return nil
}

// Pack format (upload and download): repeated records of
// id (32 bytes) || length (u32, big endian) || data. In downloads a length of
// 0xFFFFFFFF with no data marks an id the vault does not have.
const packMissing = 0xFFFFFFFF

func (s *Server) packChunks(w http.ResponseWriter, r *request) error {
	vault := r.PathValue("vault")
	type record struct {
		id   string
		data []byte
	}
	var records []record
	rest := r.body
	for len(rest) > 0 {
		if len(rest) < 36 {
			return badRequest("truncated pack record")
		}
		id := hex.EncodeToString(rest[:32])
		size := binary.BigEndian.Uint32(rest[32:36])
		rest = rest[36:]
		if size == 0 || int64(size) > s.cfg.Limits.MaxChunkBytes || int64(size) > int64(len(rest)) {
			return badRequest("pack record size is out of range")
		}
		records = append(records, record{id, rest[:size]})
		rest = rest[size:]
		if len(records) > s.cfg.Limits.MaxBatchIDs {
			return badRequest("too many chunks in one pack")
		}
	}
	stored, existing := 0, 0
	for _, rec := range records {
		created, err := s.storeChunk(r, vault, rec.id, rec.data)
		if err != nil {
			return err
		}
		if created {
			stored++
		} else {
			existing++
		}
	}
	writeJSON(w, http.StatusOK, map[string]int{"stored": stored, "existing": existing})
	return nil
}

func (s *Server) readChunk(r *request, vault, id string) ([]byte, error) {
	info, err := s.store.Chunk(r.Context(), vault, id)
	if err != nil {
		return nil, err
	}
	data, err := s.blobs.Get(vault, id, info.Digest)
	if errors.Is(err, blobstore.ErrNotFound) {
		// Recorded but absent on disk: report as corruption, not as missing,
		// so it is visible to operators.
		return nil, blobstore.ErrCorrupt
	}
	return data, err
}

func (s *Server) getChunk(w http.ResponseWriter, r *request) error {
	id := r.PathValue("id")
	if !validLong(id) {
		return badRequest("invalid chunk id")
	}
	data, err := s.readChunk(r, r.PathValue("vault"), id)
	if err != nil {
		return err
	}
	w.Header().Set("Content-Type", "application/octet-stream")
	w.Header().Set("Content-Length", strconv.Itoa(len(data)))
	_, _ = w.Write(data)
	s.metrics.Add("mochi_sync_chunk_bytes_out_total", "Bytes of chunks served.", float64(len(data)))
	return nil
}

// fetchChunks returns many chunks as one pack, stopping once the response
// would exceed the pack limit; ids not included must be requested again.
func (s *Server) fetchChunks(w http.ResponseWriter, r *request) error {
	chunkIDs, err := s.decodeIDs(r)
	if err != nil {
		return err
	}
	vault := r.PathValue("vault")
	var out bytes.Buffer
	var header [36]byte
	for _, id := range chunkIDs {
		data, err := s.readChunk(r, vault, id)
		raw, _ := hex.DecodeString(id)
		copy(header[:32], raw)
		if errors.Is(err, store.ErrNotFound) {
			binary.BigEndian.PutUint32(header[32:], packMissing)
			out.Write(header[:])
			continue
		}
		if err != nil {
			return err
		}
		if out.Len() > 0 && int64(out.Len()+36+len(data)) > s.cfg.Limits.MaxPackBytes {
			break
		}
		binary.BigEndian.PutUint32(header[32:], uint32(len(data)))
		out.Write(header[:])
		out.Write(data)
	}
	w.Header().Set("Content-Type", "application/octet-stream")
	w.Header().Set("Content-Length", strconv.Itoa(out.Len()))
	_, _ = w.Write(out.Bytes())
	s.metrics.Add("mochi_sync_chunk_bytes_out_total", "Bytes of chunks served.", float64(out.Len()))
	return nil
}

// ---- Commits and change feed ----

func (s *Server) commit(w http.ResponseWriter, r *request) error {
	var body struct {
		CommitID string `json:"commit_id"`
		Entries  []struct {
			FileKey   string   `json:"file_key"`
			ParentRev string   `json:"parent_rev"`
			RevID     string   `json:"rev_id"`
			ChunkRefs []string `json:"chunk_refs"`
			Blob      []byte   `json:"blob"`
		} `json:"entries"`
	}
	if err := decode(r, &body); err != nil {
		return err
	}
	limits := s.cfg.Limits
	if !validShort(body.CommitID) {
		return badRequest("invalid commit id")
	}
	if len(body.Entries) == 0 || len(body.Entries) > limits.MaxCommitEntries {
		return badRequest("commit entry count is out of range")
	}
	seen := map[string]bool{}
	seenRev := map[string]bool{}
	entries := make([]store.Entry, 0, len(body.Entries))
	for _, e := range body.Entries {
		if !validLong(e.FileKey) || seen[e.FileKey] {
			return badRequest("invalid or duplicate file key")
		}
		seen[e.FileKey] = true
		if e.ParentRev != "" && !validLong(e.ParentRev) {
			return badRequest("invalid parent revision")
		}
		if len(e.Blob) == 0 || int64(len(e.Blob)) > limits.MaxRevisionBytes {
			return badRequest("revision size is out of range")
		}
		// Verify each revision ID against the SHA-256 digest of its blob.
		sum := sha256.Sum256(e.Blob)
		if !validLong(e.RevID) || hex.EncodeToString(sum[:]) != e.RevID {
			return badRequest("rev_id does not match SHA-256 of the revision blob")
		}
		if seenRev[e.RevID] {
			return badRequest("duplicate revision id")
		}
		seenRev[e.RevID] = true
		if len(e.ChunkRefs) > limits.MaxChunkRefs {
			return badRequest("too many chunk references")
		}
		for _, id := range e.ChunkRefs {
			if !validLong(id) {
				return badRequest("invalid chunk reference")
			}
		}
		entries = append(entries, store.Entry{
			FileKey: e.FileKey, ParentRev: e.ParentRev, RevID: e.RevID, ChunkRefs: e.ChunkRefs, Blob: e.Blob,
		})
	}
	digest := sha256.Sum256(r.body)
	result, err := s.store.Commit(r.Context(), r.device.AccountID, r.PathValue("vault"), r.device.ID,
		body.CommitID, hex.EncodeToString(digest[:]), entries)
	if err != nil {
		return err
	}
	if !result.Replayed {
		s.metrics.Add("mochi_sync_commits_total", "Accepted commits.", 1)
		s.metrics.Add("mochi_sync_revisions_total", "Accepted revisions.", float64(len(entries)))
	}
	writeJSON(w, http.StatusOK, map[string]any{"seq": result.Seq, "replayed": result.Replayed})
	return nil
}

func queryInt(r *request, name string, fallback int64) (int64, error) {
	text := r.URL.Query().Get(name)
	if text == "" {
		return fallback, nil
	}
	value, err := strconv.ParseInt(text, 10, 64)
	if err != nil || value < 0 {
		return 0, badRequest("invalid " + name)
	}
	return value, nil
}

func (s *Server) changes(w http.ResponseWriter, r *request) error {
	since, err := queryInt(r, "since", 0)
	if err != nil {
		return err
	}
	limit, err := queryInt(r, "limit", int64(s.cfg.Limits.MaxPageChanges))
	if err != nil {
		return err
	}
	limit = min(max(limit, 1), int64(s.cfg.Limits.MaxPageChanges))
	feed, err := s.store.Changes(r.Context(), r.PathValue("vault"), since, int(limit))
	if err != nil {
		return err
	}
	writeJSON(w, http.StatusOK, feed)
	return nil
}

func (s *Server) history(w http.ResponseWriter, r *request) error {
	file := r.PathValue("file")
	if !validLong(file) {
		return badRequest("invalid file key")
	}
	before, err := queryInt(r, "before", 0)
	if err != nil {
		return err
	}
	limit, err := queryInt(r, "limit", 50)
	if err != nil {
		return err
	}
	limit = min(max(limit, 1), 200)
	revisions, err := s.store.History(r.Context(), r.PathValue("vault"), file, before, int(limit))
	if err != nil {
		return err
	}
	writeJSON(w, http.StatusOK, map[string]any{"revisions": revisions})
	return nil
}
