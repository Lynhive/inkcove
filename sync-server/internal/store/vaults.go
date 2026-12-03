package store

import (
	"context"
	"database/sql"
	"errors"
	"strings"
	"time"

	"mochi/sync-server/internal/ids"
)

const MaxVaultsPerAccount = 64

type Vault struct {
	ID      string `json:"id"`
	Created int64  `json:"created"`
	Seq     int64  `json:"seq"`
}

func (s *Store) CreateVault(ctx context.Context, accountID, vaultID, deviceID string) (Vault, error) {
	vault := Vault{ID: vaultID, Created: s.now()}
	err := s.tx(ctx, func(tx *sql.Tx) error {
		var n int
		if err := tx.QueryRowContext(ctx, `SELECT COUNT(*) FROM vaults WHERE id = ?`, vaultID).Scan(&n); err != nil {
			return err
		}
		if n > 0 {
			return ErrExists
		}
		var count int
		if err := tx.QueryRowContext(ctx, `SELECT COUNT(*) FROM vaults WHERE account_id = ?`, accountID).Scan(&count); err != nil {
			return err
		}
		if count >= MaxVaultsPerAccount {
			return ErrVaultLimit
		}
		_, err := tx.ExecContext(ctx,
			`INSERT INTO vaults (id, account_id, created, created_by) VALUES (?, ?, ?, ?)`,
			vaultID, accountID, vault.Created, deviceID)
		return err
	})
	return vault, err
}

func (s *Store) Vaults(ctx context.Context, accountID string) ([]Vault, error) {
	rows, err := s.read.QueryContext(ctx,
		`SELECT id, created, seq FROM vaults WHERE account_id = ? ORDER BY created`, accountID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Vault
	for rows.Next() {
		var v Vault
		if err := rows.Scan(&v.ID, &v.Created, &v.Seq); err != nil {
			return nil, err
		}
		out = append(out, v)
	}
	return out, rows.Err()
}

// VaultOwned reports whether the vault belongs to the account. Unknown vaults
// and vaults of other accounts are indistinguishable (ErrNotFound).
func (s *Store) VaultOwned(ctx context.Context, accountID, vaultID string) error {
	var owner string
	err := s.read.QueryRowContext(ctx, `SELECT account_id FROM vaults WHERE id = ?`, vaultID).Scan(&owner)
	if errors.Is(err, sql.ErrNoRows) || (err == nil && owner != accountID) {
		return ErrNotFound
	}
	return err
}

// ---- Keyrings ----

// ValidSlot accepts "recovery", "passphrase" and "device:<device id>".
func ValidSlot(slot string) bool {
	if slot == "recovery" || slot == "passphrase" {
		return true
	}
	id, ok := strings.CutPrefix(slot, "device:")
	return ok && ids.Short(id)
}

type Keyring struct {
	Slot       string `json:"slot"`
	Blob       []byte `json:"blob"`
	Generation int64  `json:"generation"`
	Updated    int64  `json:"updated"`
	UpdatedBy  string `json:"updated_by"`
}

func (s *Store) Keyring(ctx context.Context, vaultID, slot string) (Keyring, error) {
	k := Keyring{Slot: slot}
	err := s.read.QueryRowContext(ctx,
		`SELECT blob, generation, updated, updated_by FROM keyrings WHERE vault_id = ? AND slot = ?`, vaultID, slot).
		Scan(&k.Blob, &k.Generation, &k.Updated, &k.UpdatedBy)
	if errors.Is(err, sql.ErrNoRows) {
		return k, ErrNotFound
	}
	return k, err
}

// KeyringSlots lists slot names and generations (not blobs).
func (s *Store) KeyringSlots(ctx context.Context, vaultID string) ([]Keyring, error) {
	rows, err := s.read.QueryContext(ctx,
		`SELECT slot, generation, updated, updated_by FROM keyrings WHERE vault_id = ? ORDER BY slot`, vaultID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Keyring
	for rows.Next() {
		var k Keyring
		if err := rows.Scan(&k.Slot, &k.Generation, &k.Updated, &k.UpdatedBy); err != nil {
			return nil, err
		}
		out = append(out, k)
	}
	return out, rows.Err()
}

// KeyringWrite replaces one slot when its current generation equals Expected
// (0 = the slot must not exist). A nil Blob deletes the slot.
type KeyringWrite struct {
	Slot     string
	Blob     []byte
	Expected int64
}

// GenerationError lists the slots whose generation did not match.
type GenerationError struct {
	Current map[string]int64
}

func (e *GenerationError) Error() string { return ErrGenerationMismatch.Error() }
func (e *GenerationError) Unwrap() error { return ErrGenerationMismatch }

// WriteKeyrings applies all writes atomically, or none if any generation is
// stale. Device slots must name active devices of the vault's account, so a
// keyring can never be wrapped for a revoked or foreign device.
func (s *Store) WriteKeyrings(ctx context.Context, accountID, vaultID, deviceID string, writes []KeyringWrite) (map[string]int64, error) {
	result := map[string]int64{}
	err := s.tx(ctx, func(tx *sql.Tx) error {
		stale := map[string]int64{}
		for _, w := range writes {
			if !ValidSlot(w.Slot) {
				return ErrInvalid
			}
			var current int64
			err := tx.QueryRowContext(ctx,
				`SELECT generation FROM keyrings WHERE vault_id = ? AND slot = ?`, vaultID, w.Slot).Scan(&current)
			if err != nil && !errors.Is(err, sql.ErrNoRows) {
				return err
			}
			if current != w.Expected {
				stale[w.Slot] = current
			}
			if id, ok := strings.CutPrefix(w.Slot, "device:"); ok && w.Blob != nil {
				var active int
				if err := tx.QueryRowContext(ctx,
					`SELECT COUNT(*) FROM devices WHERE id = ? AND account_id = ? AND revoked_at IS NULL`,
					id, accountID).Scan(&active); err != nil {
					return err
				}
				if active == 0 {
					return ErrInvalid
				}
			}
		}
		if len(stale) > 0 {
			return &GenerationError{Current: stale}
		}
		now := s.now()
		for _, w := range writes {
			if w.Blob == nil {
				if _, err := tx.ExecContext(ctx,
					`DELETE FROM keyrings WHERE vault_id = ? AND slot = ?`, vaultID, w.Slot); err != nil {
					return err
				}
				result[w.Slot] = 0
				continue
			}
			if _, err := tx.ExecContext(ctx, `
				INSERT INTO keyrings (vault_id, slot, blob, generation, updated, updated_by)
				VALUES (?, ?, ?, ?, ?, ?)
				ON CONFLICT (vault_id, slot) DO UPDATE SET
					blob = excluded.blob, generation = excluded.generation,
					updated = excluded.updated, updated_by = excluded.updated_by`,
				vaultID, w.Slot, w.Blob, w.Expected+1, now, deviceID); err != nil {
				return err
			}
			result[w.Slot] = w.Expected + 1
		}
		return nil
	})
	return result, err
}

// ---- Pairings ----

const (
	PairingPending  = "pending"
	PairingClaimed  = "claimed"
	PairingApproved = "approved"
	PairingRejected = "rejected"

	maxOpenPairings = 5
)

type Pairing struct {
	ID       string  `json:"id"`
	State    string  `json:"state"`
	Device   Device  `json:"device"`
	Approver *Device `json:"approver,omitempty"`
	Created  int64   `json:"created"`
	Expires  int64   `json:"expires"`
}

func (s *Store) CreatePairing(ctx context.Context, vaultID, deviceID string, ttl time.Duration) (string, error) {
	id := ids.New()
	now := s.now()
	err := s.tx(ctx, func(tx *sql.Tx) error {
		var open int
		if err := tx.QueryRowContext(ctx, `
			SELECT COUNT(*) FROM pairings WHERE vault_id = ? AND state IN ('pending', 'claimed') AND expires >= ?`,
			vaultID, now).Scan(&open); err != nil {
			return err
		}
		if open >= maxOpenPairings {
			return ErrTooMany
		}
		_, err := tx.ExecContext(ctx, `
			INSERT INTO pairings (id, vault_id, device_id, state, created, expires) VALUES (?, ?, ?, 'pending', ?, ?)`,
			id, vaultID, deviceID, now, now+int64(ttl/time.Second))
		return err
	})
	return id, err
}

func (s *Store) pairingsWhere(ctx context.Context, clause string, args ...any) ([]Pairing, error) {
	rows, err := s.read.QueryContext(ctx, `
		SELECT p.id, p.state, p.created, p.expires, p.device_id, COALESCE(p.approver_id, '') FROM pairings p `+clause, args...)
	if err != nil {
		return nil, err
	}
	type raw struct {
		Pairing
		device, approver string
	}
	var found []raw
	for rows.Next() {
		var r raw
		if err := rows.Scan(&r.ID, &r.State, &r.Created, &r.Expires, &r.device, &r.approver); err != nil {
			rows.Close()
			return nil, err
		}
		found = append(found, r)
	}
	rows.Close()
	if err := rows.Err(); err != nil {
		return nil, err
	}
	out := make([]Pairing, 0, len(found))
	for _, r := range found {
		p := r.Pairing
		if p.Device, err = s.Device(ctx, r.device); err != nil {
			return nil, err
		}
		if r.approver != "" {
			approver, err := s.Device(ctx, r.approver)
			if err != nil {
				return nil, err
			}
			p.Approver = &approver
		}
		out = append(out, p)
	}
	return out, nil
}

// OpenPairings lists unexpired pending or claimed requests for a vault.
func (s *Store) OpenPairings(ctx context.Context, vaultID string) ([]Pairing, error) {
	return s.pairingsWhere(ctx, `WHERE p.vault_id = ? AND p.state IN ('pending', 'claimed') AND p.expires >= ? ORDER BY p.created`,
		vaultID, s.now())
}

func (s *Store) Pairing(ctx context.Context, vaultID, id string) (Pairing, error) {
	found, err := s.pairingsWhere(ctx, `WHERE p.vault_id = ? AND p.id = ?`, vaultID, id)
	if err != nil {
		return Pairing{}, err
	}
	if len(found) == 0 {
		return Pairing{}, ErrNotFound
	}
	p := found[0]
	if (p.State == PairingPending || p.State == PairingClaimed) && p.Expires < s.now() {
		p.State = PairingRejected
	}
	return p, nil
}

// AdvancePairing moves a pairing through claim → approve, or rejects it.
// Only another active device may claim; only the claimer may approve, and
// approval requires that a keyring for the requester has been written.
func (s *Store) AdvancePairing(ctx context.Context, vaultID, id, actor, next string) error {
	return s.tx(ctx, func(tx *sql.Tx) error {
		var state, requester string
		var approver sql.NullString
		var expires int64
		err := tx.QueryRowContext(ctx,
			`SELECT state, device_id, approver_id, expires FROM pairings WHERE vault_id = ? AND id = ?`, vaultID, id).
			Scan(&state, &requester, &approver, &expires)
		if errors.Is(err, sql.ErrNoRows) {
			return ErrNotFound
		}
		if err != nil {
			return err
		}
		if expires < s.now() || (state != PairingPending && state != PairingClaimed) {
			return ErrInvalid
		}
		switch next {
		case PairingClaimed:
			if actor == requester || state != PairingPending {
				return ErrInvalid
			}
			_, err = tx.ExecContext(ctx, `UPDATE pairings SET state = 'claimed', approver_id = ? WHERE id = ?`, actor, id)
		case PairingApproved:
			if state != PairingClaimed || approver.String != actor {
				return ErrInvalid
			}
			var wrapped int
			if err := tx.QueryRowContext(ctx, `SELECT COUNT(*) FROM keyrings WHERE vault_id = ? AND slot = ?`,
				vaultID, "device:"+requester).Scan(&wrapped); err != nil {
				return err
			}
			if wrapped == 0 {
				return ErrInvalid
			}
			_, err = tx.ExecContext(ctx, `UPDATE pairings SET state = 'approved' WHERE id = ?`, id)
		case PairingRejected:
			_, err = tx.ExecContext(ctx, `UPDATE pairings SET state = 'rejected' WHERE id = ?`, id)
		default:
			return ErrInvalid
		}
		return err
	})
}
