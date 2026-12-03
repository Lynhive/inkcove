// Package store keeps all server metadata in SQLite (WAL mode).
//
// Writes go through a single connection, so every mutating operation is one
// serialized transaction: the commit path (CAS checks, chunk existence, quota,
// revision inserts, head updates, refcounts and sequence assignment) either
// applies completely or not at all. Reads use a separate pool and see
// consistent WAL snapshots.
package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"net/url"
	"path/filepath"
	"time"

	_ "modernc.org/sqlite"
)

var (
	ErrNotFound           = errors.New("not found")
	ErrExists             = errors.New("already exists")
	ErrQuota              = errors.New("storage quota exceeded")
	ErrInvalidToken       = errors.New("enrollment token is invalid, expired or already used")
	ErrRevoked            = errors.New("device is revoked")
	ErrCommitIDReused     = errors.New("commit id was already used for a different commit")
	ErrInvalid            = errors.New("invalid request")
	ErrGenerationMismatch = errors.New("keyring generation does not match")
	ErrTooMany            = errors.New("too many pending requests")
	ErrVaultLimit         = errors.New("vault limit reached")
	ErrCheckpointAhead    = errors.New("checkpoint is ahead of the server; the server may have been rolled back")
)

type Store struct {
	write *sql.DB
	read  *sql.DB
	// Now is the clock; tests replace it.
	Now func() time.Time
	// MaxPageBytes bounds total raw blob + chunk_refs bytes returned by Changes
	// and History. Zero uses DefaultMaxPageBytes.
	MaxPageBytes int64
}

func dsn(path string, readOnly bool) string {
	query := url.Values{}
	query.Add("_pragma", "busy_timeout(10000)")
	query.Add("_pragma", "foreign_keys(1)")
	query.Add("_pragma", "synchronous(FULL)")
	if readOnly {
		query.Add("_pragma", "query_only(1)")
	} else {
		query.Add("_pragma", "journal_mode(WAL)")
		query.Set("_txlock", "immediate")
	}
	return "file:" + filepath.ToSlash(path) + "?" + query.Encode()
}

// Open opens (creating if needed) the database and applies pending migrations.
func Open(ctx context.Context, path string) (*Store, error) {
	write, err := sql.Open("sqlite", dsn(path, false))
	if err != nil {
		return nil, err
	}
	write.SetMaxOpenConns(1)
	write.SetConnMaxLifetime(0)
	s := &Store{write: write, Now: time.Now}
	if err := s.migrate(ctx); err != nil {
		write.Close()
		return nil, err
	}
	read, err := sql.Open("sqlite", dsn(path, true))
	if err != nil {
		write.Close()
		return nil, err
	}
	read.SetMaxOpenConns(8)
	s.read = read
	return s, nil
}

func (s *Store) Close() error {
	return errors.Join(s.read.Close(), s.write.Close())
}

func (s *Store) now() int64 { return s.Now().Unix() }

// Ping checks that both pools can execute a query.
func (s *Store) Ping(ctx context.Context) error {
	var one int
	if err := s.read.QueryRowContext(ctx, "SELECT 1").Scan(&one); err != nil {
		return err
	}
	return s.write.PingContext(ctx)
}

func (s *Store) tx(ctx context.Context, fn func(*sql.Tx) error) error {
	tx, err := s.write.BeginTx(ctx, nil)
	if err != nil {
		return err
	}
	if err := fn(tx); err != nil {
		_ = tx.Rollback()
		return err
	}
	return tx.Commit()
}

func (s *Store) readTx(ctx context.Context, fn func(*sql.Tx) error) error {
	tx, err := s.read.BeginTx(ctx, &sql.TxOptions{ReadOnly: true})
	if err != nil {
		return err
	}
	defer tx.Rollback()
	return fn(tx)
}

var migrations = []string{
	// 1: initial schema.
	`
CREATE TABLE accounts (
	id TEXT PRIMARY KEY,
	name TEXT NOT NULL,
	quota_bytes INTEGER NOT NULL DEFAULT 0,
	used_bytes INTEGER NOT NULL DEFAULT 0,
	created INTEGER NOT NULL,
	disabled INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE enrollment_tokens (
	hash TEXT PRIMARY KEY,
	account_id TEXT NOT NULL REFERENCES accounts(id),
	issued_by TEXT NOT NULL,
	created INTEGER NOT NULL,
	expires INTEGER NOT NULL,
	used_by TEXT,
	used_at INTEGER
);
CREATE TABLE devices (
	id TEXT PRIMARY KEY,
	account_id TEXT NOT NULL REFERENCES accounts(id),
	name TEXT NOT NULL,
	signing_key TEXT NOT NULL UNIQUE,
	agreement_key TEXT NOT NULL,
	created INTEGER NOT NULL,
	last_seen INTEGER NOT NULL,
	revoked_at INTEGER,
	revoked_by TEXT
);
CREATE INDEX devices_account ON devices(account_id);
CREATE TABLE vaults (
	id TEXT PRIMARY KEY,
	account_id TEXT NOT NULL REFERENCES accounts(id),
	created INTEGER NOT NULL,
	created_by TEXT NOT NULL,
	seq INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX vaults_account ON vaults(account_id);
CREATE TABLE keyrings (
	vault_id TEXT NOT NULL REFERENCES vaults(id),
	slot TEXT NOT NULL,
	blob BLOB NOT NULL,
	generation INTEGER NOT NULL,
	updated INTEGER NOT NULL,
	updated_by TEXT NOT NULL,
	PRIMARY KEY (vault_id, slot)
);
CREATE TABLE pairings (
	id TEXT PRIMARY KEY,
	vault_id TEXT NOT NULL REFERENCES vaults(id),
	device_id TEXT NOT NULL REFERENCES devices(id),
	approver_id TEXT,
	state TEXT NOT NULL,
	created INTEGER NOT NULL,
	expires INTEGER NOT NULL
);
CREATE INDEX pairings_vault ON pairings(vault_id, state);
CREATE TABLE chunks (
	vault_id TEXT NOT NULL REFERENCES vaults(id),
	id TEXT NOT NULL,
	size INTEGER NOT NULL,
	digest TEXT NOT NULL,
	refs INTEGER NOT NULL DEFAULT 0,
	created INTEGER NOT NULL,
	zero_since INTEGER,
	PRIMARY KEY (vault_id, id)
);
CREATE INDEX chunks_unreferenced ON chunks(zero_since) WHERE refs = 0;
CREATE TABLE commits (
	vault_id TEXT NOT NULL REFERENCES vaults(id),
	seq INTEGER NOT NULL,
	commit_id TEXT NOT NULL,
	device_id TEXT NOT NULL,
	request_hash TEXT NOT NULL,
	created INTEGER NOT NULL,
	PRIMARY KEY (vault_id, seq),
	UNIQUE (vault_id, commit_id)
);
CREATE TABLE revisions (
	vault_id TEXT NOT NULL REFERENCES vaults(id),
	rev_id TEXT NOT NULL,
	file_key TEXT NOT NULL,
	parent_rev TEXT NOT NULL,
	seq INTEGER NOT NULL,
	device_id TEXT NOT NULL,
	chunk_refs TEXT NOT NULL,
	blob BLOB NOT NULL,
	created INTEGER NOT NULL,
	superseded INTEGER,
	PRIMARY KEY (vault_id, rev_id)
);
CREATE INDEX revisions_feed ON revisions(vault_id, seq);
CREATE INDEX revisions_file ON revisions(vault_id, file_key, seq);
CREATE INDEX revisions_superseded ON revisions(superseded) WHERE superseded IS NOT NULL;
CREATE TABLE heads (
	vault_id TEXT NOT NULL REFERENCES vaults(id),
	file_key TEXT NOT NULL,
	rev_id TEXT NOT NULL,
	PRIMARY KEY (vault_id, file_key)
);
`,
}

// SchemaVersion is the number of migrations this build knows.
func SchemaVersion() int { return len(migrations) }

func (s *Store) migrate(ctx context.Context) error {
	if _, err := s.write.ExecContext(ctx,
		`CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, applied INTEGER NOT NULL)`); err != nil {
		return fmt.Errorf("create migrations table: %w", err)
	}
	var current int
	if err := s.write.QueryRowContext(ctx,
		`SELECT COALESCE(MAX(version), 0) FROM schema_migrations`).Scan(&current); err != nil {
		return err
	}
	if current > len(migrations) {
		return fmt.Errorf("database schema version %d is newer than this server (%d); upgrade the server", current, len(migrations))
	}
	for version := current + 1; version <= len(migrations); version++ {
		err := s.tx(ctx, func(tx *sql.Tx) error {
			if _, err := tx.ExecContext(ctx, migrations[version-1]); err != nil {
				return err
			}
			_, err := tx.ExecContext(ctx, `INSERT INTO schema_migrations (version, applied) VALUES (?, ?)`, version, s.now())
			return err
		})
		if err != nil {
			return fmt.Errorf("apply migration %d: %w", version, err)
		}
	}
	return nil
}

// Backup writes a consistent snapshot of the database to path.
func (s *Store) Backup(ctx context.Context, path string) error {
	_, err := s.write.ExecContext(ctx, `VACUUM INTO ?`, path)
	return err
}
