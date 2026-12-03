package store

import (
	"context"
	"database/sql"
	"errors"
	"sort"
	"strings"
	"time"
)

// ---- Chunks ----

type ChunkInfo struct {
	Size   int64
	Digest string
	Refs   int64
}

func (s *Store) Chunk(ctx context.Context, vaultID, id string) (ChunkInfo, error) {
	var c ChunkInfo
	err := s.read.QueryRowContext(ctx,
		`SELECT size, digest, refs FROM chunks WHERE vault_id = ? AND id = ?`, vaultID, id).Scan(&c.Size, &c.Digest, &c.Refs)
	if errors.Is(err, sql.ErrNoRows) {
		return c, ErrNotFound
	}
	return c, err
}

// RenewChunkGrace refreshes zero_since for an existing unreferenced chunk so
// GC cannot delete it before the uploading client commits. It returns false if
// the chunk row no longer exists (e.g. GC collected it concurrently).
func (s *Store) RenewChunkGrace(ctx context.Context, vaultID, id string) (bool, error) {
	exists := false
	err := s.tx(ctx, func(tx *sql.Tx) error {
		var refs int64
		err := tx.QueryRowContext(ctx,
			`SELECT refs FROM chunks WHERE vault_id = ? AND id = ?`, vaultID, id).Scan(&refs)
		if errors.Is(err, sql.ErrNoRows) {
			return nil
		}
		if err != nil {
			return err
		}
		exists = true
		if refs == 0 {
			if _, err := tx.ExecContext(ctx,
				`UPDATE chunks SET zero_since = ? WHERE vault_id = ? AND id = ? AND refs = 0`,
				s.now(), vaultID, id); err != nil {
				return err
			}
		}
		return nil
	})
	return exists, err
}

// MissingChunks returns the ids the vault does not have. Unreferenced chunks
// that are reported present get their grace period renewed, so a client that
// skips an upload because of this answer is not raced by garbage collection.
func (s *Store) MissingChunks(ctx context.Context, vaultID string, chunkIDs []string) ([]string, error) {
	if len(chunkIDs) == 0 {
		return []string{}, nil
	}
	const queryBatch = 500
	found := make(map[string]int64, len(chunkIDs))
	unique := uniqueSorted(chunkIDs)
	err := s.readTx(ctx, func(tx *sql.Tx) error {
		for start := 0; start < len(unique); start += queryBatch {
			end := min(start+queryBatch, len(unique))
			batch := unique[start:end]
			args := make([]any, 0, len(batch)+1)
			args = append(args, vaultID)
			for _, id := range batch {
				args = append(args, id)
			}
			query := `SELECT id, refs FROM chunks WHERE vault_id = ? AND id IN (?` + strings.Repeat(",?", len(batch)-1) + `)`
			rows, err := tx.QueryContext(ctx, query, args...)
			if err != nil {
				return err
			}
			for rows.Next() {
				var id string
				var refs int64
				if err := rows.Scan(&id, &refs); err != nil {
					rows.Close()
					return err
				}
				found[id] = refs
			}
			if err := rows.Err(); err != nil {
				rows.Close()
				return err
			}
			rows.Close()
		}
		return nil
	})
	if err != nil {
		return nil, err
	}

	missing := []string{}
	zeroSet := map[string]bool{}
	for _, id := range chunkIDs {
		refs, ok := found[id]
		if !ok {
			missing = append(missing, id)
		} else if refs == 0 {
			zeroSet[id] = true
		}
	}
	if len(zeroSet) == 0 {
		return missing, nil
	}

	zeroRefs := make([]string, 0, len(zeroSet))
	for id := range zeroSet {
		zeroRefs = append(zeroRefs, id)
	}
	sort.Strings(zeroRefs)

	err = s.tx(ctx, func(tx *sql.Tx) error {
		now := s.now()
		for start := 0; start < len(zeroRefs); start += queryBatch {
			end := min(start+queryBatch, len(zeroRefs))
			batch := zeroRefs[start:end]
			args := make([]any, 0, len(batch)+2)
			args = append(args, now, vaultID)
			for _, id := range batch {
				args = append(args, id)
			}
			stmt := `UPDATE chunks SET zero_since = ? WHERE vault_id = ? AND refs = 0 AND id IN (?` + strings.Repeat(",?", len(batch)-1) + `)`
			if _, err := tx.ExecContext(ctx, stmt, args...); err != nil {
				return err
			}
		}
		return nil
	})
	return missing, err
}

// RecordChunk registers an uploaded chunk, charging it to the account quota.
// It returns false when the chunk already existed (renewing its GC grace
// period if it is currently unreferenced).
func (s *Store) RecordChunk(ctx context.Context, accountID, vaultID, id string, size int64, digest string) (bool, error) {
	created := false
	err := s.tx(ctx, func(tx *sql.Tx) error {
		var refs int64
		err := tx.QueryRowContext(ctx,
			`SELECT refs FROM chunks WHERE vault_id = ? AND id = ?`, vaultID, id).Scan(&refs)
		if err == nil {
			if refs == 0 {
				if _, err := tx.ExecContext(ctx,
					`UPDATE chunks SET zero_since = ? WHERE vault_id = ? AND id = ? AND refs = 0`,
					s.now(), vaultID, id); err != nil {
					return err
				}
			}
			return nil
		}
		if !errors.Is(err, sql.ErrNoRows) {
			return err
		}
		if err := charge(ctx, tx, accountID, size); err != nil {
			return err
		}
		now := s.now()
		if _, err := tx.ExecContext(ctx, `
			INSERT INTO chunks (vault_id, id, size, digest, refs, created, zero_since) VALUES (?, ?, ?, ?, 0, ?, ?)`,
			vaultID, id, size, digest, now, now); err != nil {
			return err
		}
		created = true
		return nil
	})
	return created, err
}

// charge adds bytes to the account's usage, enforcing its quota (0 = none).
func charge(ctx context.Context, tx *sql.Tx, accountID string, bytes int64) error {
	var quota, used int64
	if err := tx.QueryRowContext(ctx,
		`SELECT quota_bytes, used_bytes FROM accounts WHERE id = ?`, accountID).Scan(&quota, &used); err != nil {
		return err
	}
	if bytes > 0 && quota > 0 && used+bytes > quota {
		return ErrQuota
	}
	_, err := tx.ExecContext(ctx, `UPDATE accounts SET used_bytes = used_bytes + ? WHERE id = ?`, bytes, accountID)
	return err
}

// ---- Commits ----

type Entry struct {
	FileKey   string
	ParentRev string // "" when the file is being created
	RevID     string
	ChunkRefs []string
	Blob      []byte
}

type CommitResult struct {
	Seq      int64
	Replayed bool
}

type Conflict struct {
	FileKey string `json:"file_key"`
	Head    string `json:"head"` // "" when the file has no head
}

type ConflictError struct{ Conflicts []Conflict }

func (e *ConflictError) Error() string { return "commit conflicts with newer revisions" }

type MissingChunksError struct{ IDs []string }

func (e *MissingChunksError) Error() string { return "commit references chunks that were not uploaded" }

// Commit applies a set of revisions atomically using per-file compare-and-swap.
// Entries must already be validated (ids, rev_id = SHA-256(blob), limits).
// Retrying with the same commit id and request hash returns the original
// result without applying anything.
func (s *Store) Commit(ctx context.Context, accountID, vaultID, deviceID, commitID, requestHash string, entries []Entry) (CommitResult, error) {
	var result CommitResult
	err := s.tx(ctx, func(tx *sql.Tx) error {
		var priorHash string
		err := tx.QueryRowContext(ctx,
			`SELECT seq, request_hash FROM commits WHERE vault_id = ? AND commit_id = ?`, vaultID, commitID).
			Scan(&result.Seq, &priorHash)
		if err == nil {
			if priorHash != requestHash {
				return ErrCommitIDReused
			}
			result.Replayed = true
			return nil
		}
		if !errors.Is(err, sql.ErrNoRows) {
			return err
		}

		heads := make([]string, len(entries))
		var conflicts []Conflict
		for i, e := range entries {
			err := tx.QueryRowContext(ctx,
				`SELECT rev_id FROM heads WHERE vault_id = ? AND file_key = ?`, vaultID, e.FileKey).Scan(&heads[i])
			if err != nil && !errors.Is(err, sql.ErrNoRows) {
				return err
			}
			if heads[i] != e.ParentRev {
				conflicts = append(conflicts, Conflict{FileKey: e.FileKey, Head: heads[i]})
			}
		}
		if len(conflicts) > 0 {
			return &ConflictError{Conflicts: conflicts}
		}

		var missing []string
		seen := map[string]bool{}
		seenRev := map[string]bool{}
		for _, e := range entries {
			if seenRev[e.RevID] {
				return ErrInvalid
			}
			seenRev[e.RevID] = true
			var exists int
			if err := tx.QueryRowContext(ctx,
				`SELECT COUNT(*) FROM revisions WHERE vault_id = ? AND rev_id = ?`, vaultID, e.RevID).Scan(&exists); err != nil {
				return err
			}
			if exists > 0 {
				return ErrExists
			}
			for _, id := range e.ChunkRefs {
				if seen[id] {
					continue
				}
				seen[id] = true
				var n int
				if err := tx.QueryRowContext(ctx,
					`SELECT COUNT(*) FROM chunks WHERE vault_id = ? AND id = ?`, vaultID, id).Scan(&n); err != nil {
					return err
				}
				if n == 0 {
					missing = append(missing, id)
				}
			}
		}
		if len(missing) > 0 {
			sort.Strings(missing)
			return &MissingChunksError{IDs: missing}
		}

		var bytes int64
		for _, e := range entries {
			bytes += int64(len(e.Blob))
		}
		if err := charge(ctx, tx, accountID, bytes); err != nil {
			return err
		}

		if err := tx.QueryRowContext(ctx,
			`UPDATE vaults SET seq = seq + 1 WHERE id = ? RETURNING seq`, vaultID).Scan(&result.Seq); err != nil {
			return err
		}
		now := s.now()
		if _, err := tx.ExecContext(ctx, `
			INSERT INTO commits (vault_id, seq, commit_id, device_id, request_hash, created) VALUES (?, ?, ?, ?, ?, ?)`,
			vaultID, result.Seq, commitID, deviceID, requestHash, now); err != nil {
			return err
		}
		for i, e := range entries {
			if heads[i] != "" {
				if _, err := tx.ExecContext(ctx,
					`UPDATE revisions SET superseded = ? WHERE vault_id = ? AND rev_id = ?`, now, vaultID, heads[i]); err != nil {
					return err
				}
			}
			refs := uniqueSorted(e.ChunkRefs)
			if _, err := tx.ExecContext(ctx, `
				INSERT INTO revisions (vault_id, rev_id, file_key, parent_rev, seq, device_id, chunk_refs, blob, created)
				VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
				vaultID, e.RevID, e.FileKey, e.ParentRev, result.Seq, deviceID, strings.Join(refs, " "), e.Blob, now); err != nil {
				return err
			}
			if _, err := tx.ExecContext(ctx, `
				INSERT INTO heads (vault_id, file_key, rev_id) VALUES (?, ?, ?)
				ON CONFLICT (vault_id, file_key) DO UPDATE SET rev_id = excluded.rev_id`,
				vaultID, e.FileKey, e.RevID); err != nil {
				return err
			}
			for _, id := range refs {
				if _, err := tx.ExecContext(ctx,
					`UPDATE chunks SET refs = refs + 1, zero_since = NULL WHERE vault_id = ? AND id = ?`, vaultID, id); err != nil {
					return err
				}
			}
		}
		return nil
	})
	return result, err
}

func uniqueSorted(values []string) []string {
	out := append([]string(nil), values...)
	sort.Strings(out)
	n := 0
	for i, v := range out {
		if i == 0 || v != out[n-1] {
			out[n] = v
			n++
		}
	}
	return out[:n]
}

// ---- Change feed and history ----

type Change struct {
	Seq       int64    `json:"seq"`
	FileKey   string   `json:"file_key"`
	RevID     string   `json:"rev_id"`
	ParentRev string   `json:"parent_rev,omitempty"`
	ChunkRefs []string `json:"chunk_refs"`
	Blob      []byte   `json:"blob"`
	DeviceID  string   `json:"device_id"`
	Created   int64    `json:"created"`
}

type Feed struct {
	Changes []Change `json:"changes"`
	// Next is the checkpoint to request after applying these changes.
	Next int64 `json:"next"`
	More bool  `json:"more"`
}

// DefaultMaxPageBytes bounds total raw blob and chunk reference bytes returned
// by a single Changes or History page. At least one complete commit (Changes)
// or one revision (History) is always returned so pagination makes progress.
const DefaultMaxPageBytes int64 = 16 << 20

func (s *Store) maxPageBytes() int64 {
	if s.MaxPageBytes > 0 {
		return s.MaxPageBytes
	}
	return DefaultMaxPageBytes
}

const changeColumns = `seq, file_key, rev_id, parent_rev, chunk_refs, blob, device_id, created`

func scanChangeRow(rows *sql.Rows) (Change, int64, error) {
	var c Change
	var refs string
	if err := rows.Scan(&c.Seq, &c.FileKey, &c.RevID, &c.ParentRev, &refs, &c.Blob, &c.DeviceID, &c.Created); err != nil {
		return c, 0, err
	}
	c.ChunkRefs = []string{}
	if refs != "" {
		c.ChunkRefs = strings.Split(refs, " ")
	}
	return c, int64(len(c.Blob)) + int64(len(refs)), nil
}

// Changes returns revisions committed after `since`, in commit order. A page
// holds about `limit` revisions bounded by the page byte budget, and never
// splits a commit, so clients always observe multi-file commits atomically.
// Superseded revisions removed by retention are simply absent: the newer
// revision appears later in the feed.
func (s *Store) Changes(ctx context.Context, vaultID string, since int64, limit int) (Feed, error) {
	var feed Feed
	budget := s.maxPageBytes()
	err := s.readTx(ctx, func(tx *sql.Tx) error {
		var head int64
		if err := tx.QueryRowContext(ctx, `SELECT seq FROM vaults WHERE id = ?`, vaultID).Scan(&head); err != nil {
			return err
		}
		if since > head {
			return ErrCheckpointAhead
		}
		var bound int64
		err := tx.QueryRowContext(ctx, `
			SELECT seq FROM revisions WHERE vault_id = ? AND seq > ? ORDER BY seq LIMIT 1 OFFSET ?`,
			vaultID, since, limit-1).Scan(&bound)
		if errors.Is(err, sql.ErrNoRows) {
			bound = head
		} else if err != nil {
			return err
		}
		rows, err := tx.QueryContext(ctx, `
			SELECT `+changeColumns+` FROM revisions WHERE vault_id = ? AND seq > ? AND seq <= ? ORDER BY seq, rowid`,
			vaultID, since, bound)
		if err != nil {
			return err
		}
		defer rows.Close()

		changes := []Change{}
		var totalBytes int64
		lastSeq := since
		var curSeq int64
		var curCommit []Change
		var curBytes int64
		truncated := false

		for rows.Next() {
			c, rowBytes, err := scanChangeRow(rows)
			if err != nil {
				return err
			}
			if len(curCommit) > 0 && c.Seq != curSeq {
				changes = append(changes, curCommit...)
				totalBytes += curBytes
				lastSeq = curSeq
				curCommit = curCommit[:0]
				curBytes = 0
			}
			if len(changes) > 0 && totalBytes+curBytes+rowBytes > budget {
				truncated = true
				break
			}
			curSeq = c.Seq
			curCommit = append(curCommit, c)
			curBytes += rowBytes
		}
		if !truncated {
			if err := rows.Err(); err != nil {
				return err
			}
			if len(curCommit) > 0 {
				changes = append(changes, curCommit...)
				lastSeq = curSeq
			}
		}

		feed.Changes = changes
		if truncated {
			feed.Next = lastSeq
			feed.More = true
		} else {
			feed.Next = bound
			feed.More = bound < head
		}
		return nil
	})
	return feed, err
}

// History lists the retained revisions of one file, newest first.
func (s *Store) History(ctx context.Context, vaultID, fileKey string, before int64, limit int) ([]Change, error) {
	if before <= 0 {
		before = 1 << 62
	}
	rows, err := s.read.QueryContext(ctx, `
		SELECT `+changeColumns+` FROM revisions
		WHERE vault_id = ? AND file_key = ? AND seq < ? ORDER BY seq DESC LIMIT ?`,
		vaultID, fileKey, before, limit)
	if err != nil {
		return nil, err
	}
	defer rows.Close()

	budget := s.maxPageBytes()
	out := []Change{}
	var totalBytes int64
	truncated := false
	for rows.Next() {
		c, rowBytes, err := scanChangeRow(rows)
		if err != nil {
			return nil, err
		}
		if len(out) > 0 && totalBytes+rowBytes > budget {
			truncated = true
			break
		}
		out = append(out, c)
		totalBytes += rowBytes
	}
	if !truncated {
		if err := rows.Err(); err != nil {
			return nil, err
		}
	}
	return out, nil
}

// ---- Retention and garbage collection ----

type ChunkAddress struct{ Vault, ID string }

// PruneRevisions deletes superseded revisions older than the retention window
// and releases their chunk references. Head revisions are never pruned.
func (s *Store) PruneRevisions(ctx context.Context, retention time.Duration, batch int) (int, error) {
	cutoff := s.now() - int64(retention/time.Second)
	pruned := 0
	err := s.tx(ctx, func(tx *sql.Tx) error {
		rows, err := tx.QueryContext(ctx, `
			SELECT r.vault_id, r.rev_id, r.chunk_refs, length(r.blob), v.account_id
			FROM revisions r JOIN vaults v ON v.id = r.vault_id
			WHERE r.superseded IS NOT NULL AND r.superseded < ? LIMIT ?`, cutoff, batch)
		if err != nil {
			return err
		}
		type victim struct {
			vault, rev, refs, account string
			size                      int64
		}
		var victims []victim
		for rows.Next() {
			var v victim
			if err := rows.Scan(&v.vault, &v.rev, &v.refs, &v.size, &v.account); err != nil {
				rows.Close()
				return err
			}
			victims = append(victims, v)
		}
		rows.Close()
		if err := rows.Err(); err != nil {
			return err
		}
		now := s.now()
		for _, v := range victims {
			if v.refs != "" {
				for _, id := range strings.Split(v.refs, " ") {
					if _, err := tx.ExecContext(ctx, `
						UPDATE chunks SET refs = refs - 1,
							zero_since = CASE WHEN refs = 1 THEN ? ELSE zero_since END
						WHERE vault_id = ? AND id = ?`, now, v.vault, id); err != nil {
						return err
					}
				}
			}
			if _, err := tx.ExecContext(ctx,
				`DELETE FROM revisions WHERE vault_id = ? AND rev_id = ?`, v.vault, v.rev); err != nil {
				return err
			}
			if _, err := tx.ExecContext(ctx,
				`UPDATE accounts SET used_bytes = MAX(0, used_bytes - ?) WHERE id = ?`, v.size, v.account); err != nil {
				return err
			}
		}
		pruned = len(victims)
		return nil
	})
	return pruned, err
}

// CollectChunks removes unreferenced chunk records whose grace period has
// passed and returns their addresses so the caller can delete the blobs.
func (s *Store) CollectChunks(ctx context.Context, grace time.Duration, batch int) ([]ChunkAddress, error) {
	cutoff := s.now() - int64(grace/time.Second)
	var out []ChunkAddress
	err := s.tx(ctx, func(tx *sql.Tx) error {
		rows, err := tx.QueryContext(ctx, `
			SELECT c.vault_id, c.id, c.size, v.account_id FROM chunks c JOIN vaults v ON v.id = c.vault_id
			WHERE c.refs = 0 AND c.zero_since < ? LIMIT ?`, cutoff, batch)
		if err != nil {
			return err
		}
		type victim struct {
			addr    ChunkAddress
			size    int64
			account string
		}
		var victims []victim
		for rows.Next() {
			var v victim
			if err := rows.Scan(&v.addr.Vault, &v.addr.ID, &v.size, &v.account); err != nil {
				rows.Close()
				return err
			}
			victims = append(victims, v)
		}
		rows.Close()
		if err := rows.Err(); err != nil {
			return err
		}
		for _, v := range victims {
			if _, err := tx.ExecContext(ctx,
				`DELETE FROM chunks WHERE vault_id = ? AND id = ? AND refs = 0`, v.addr.Vault, v.addr.ID); err != nil {
				return err
			}
			if _, err := tx.ExecContext(ctx,
				`UPDATE accounts SET used_bytes = MAX(0, used_bytes - ?) WHERE id = ?`, v.size, v.account); err != nil {
				return err
			}
			out = append(out, v.addr)
		}
		return nil
	})
	return out, err
}

// ChunkExists is used by blob deletion to re-check under the blob lock.
func (s *Store) ChunkExists(ctx context.Context, vaultID, id string) (bool, error) {
	var n int
	err := s.write.QueryRowContext(ctx,
		`SELECT COUNT(*) FROM chunks WHERE vault_id = ? AND id = ?`, vaultID, id).Scan(&n)
	return n > 0, err
}

// ExpireRecords drops used or expired enrollment tokens, finished pairings
// and idempotency records older than `age`.
func (s *Store) ExpireRecords(ctx context.Context, age time.Duration) error {
	cutoff := s.now() - int64(age/time.Second)
	return s.tx(ctx, func(tx *sql.Tx) error {
		for _, stmt := range []string{
			`DELETE FROM enrollment_tokens WHERE expires < ?`,
			`DELETE FROM pairings WHERE expires < ?`,
			`DELETE FROM commits WHERE created < ?`,
		} {
			if _, err := tx.ExecContext(ctx, stmt, cutoff); err != nil {
				return err
			}
		}
		return nil
	})
}

// ---- Consistency checks ----

type FsckReport struct {
	Chunks        int      `json:"chunks"`
	MissingBlobs  []string `json:"missing_blobs"`
	CorruptBlobs  []string `json:"corrupt_blobs"`
	RefMismatches int      `json:"ref_mismatches"`
	UsageFixed    int      `json:"usage_fixed"`
}

// AllChunks streams every chunk record (vault, id, digest).
func (s *Store) AllChunks(ctx context.Context, visit func(vault, id, digest string) error) error {
	rows, err := s.read.QueryContext(ctx, `SELECT vault_id, id, digest FROM chunks`)
	if err != nil {
		return err
	}
	defer rows.Close()
	for rows.Next() {
		var vault, id, digest string
		if err := rows.Scan(&vault, &id, &digest); err != nil {
			return err
		}
		if err := visit(vault, id, digest); err != nil {
			return err
		}
	}
	return rows.Err()
}

// RepairCounters recomputes chunk reference counts and account usage from
// the revisions table. It returns how many rows were corrected.
func (s *Store) RepairCounters(ctx context.Context, apply bool) (refs int, usage int, err error) {
	err = s.tx(ctx, func(tx *sql.Tx) error {
		expected := map[ChunkAddress]int64{}
		rows, err := tx.QueryContext(ctx, `SELECT vault_id, chunk_refs FROM revisions WHERE chunk_refs != ''`)
		if err != nil {
			return err
		}
		for rows.Next() {
			var vault, list string
			if err := rows.Scan(&vault, &list); err != nil {
				rows.Close()
				return err
			}
			for _, id := range strings.Split(list, " ") {
				expected[ChunkAddress{vault, id}]++
			}
		}
		if err := rows.Err(); err != nil {
			rows.Close()
			return err
		}
		rows.Close()
		rows, err = tx.QueryContext(ctx, `SELECT vault_id, id, refs FROM chunks`)
		if err != nil {
			return err
		}
		type fix struct {
			addr ChunkAddress
			want int64
		}
		var fixes []fix
		for rows.Next() {
			var addr ChunkAddress
			var have int64
			if err := rows.Scan(&addr.Vault, &addr.ID, &have); err != nil {
				rows.Close()
				return err
			}
			if want := expected[addr]; want != have {
				fixes = append(fixes, fix{addr, want})
			}
		}
		if err := rows.Err(); err != nil {
			rows.Close()
			return err
		}
		rows.Close()
		refs = len(fixes)
		now := s.now()
		if apply {
			for _, f := range fixes {
				if _, err := tx.ExecContext(ctx, `
					UPDATE chunks SET refs = ?, zero_since = CASE WHEN ? = 0 THEN COALESCE(zero_since, ?) ELSE NULL END
					WHERE vault_id = ? AND id = ?`, f.want, f.want, now, f.addr.Vault, f.addr.ID); err != nil {
					return err
				}
			}
		}
		res, err := tx.ExecContext(ctx, `
			UPDATE accounts SET used_bytes = (
				COALESCE((SELECT SUM(c.size) FROM chunks c JOIN vaults v ON v.id = c.vault_id WHERE v.account_id = accounts.id), 0) +
				COALESCE((SELECT SUM(length(r.blob)) FROM revisions r JOIN vaults v ON v.id = r.vault_id WHERE v.account_id = accounts.id), 0))
			WHERE used_bytes != (
				COALESCE((SELECT SUM(c.size) FROM chunks c JOIN vaults v ON v.id = c.vault_id WHERE v.account_id = accounts.id), 0) +
				COALESCE((SELECT SUM(length(r.blob)) FROM revisions r JOIN vaults v ON v.id = r.vault_id WHERE v.account_id = accounts.id), 0))`)
		if err != nil {
			return err
		}
		n, _ := res.RowsAffected()
		usage = int(n)
		if !apply {
			return errDryRun
		}
		return nil
	})
	if errors.Is(err, errDryRun) {
		err = nil
	}
	return refs, usage, err
}

var errDryRun = errors.New("dry run")
