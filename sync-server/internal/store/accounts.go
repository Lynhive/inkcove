package store

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"errors"
	"time"

	"mochi/sync-server/internal/ids"
)

type Account struct {
	ID         string `json:"id"`
	Name       string `json:"name"`
	QuotaBytes int64  `json:"quota_bytes"`
	UsedBytes  int64  `json:"used_bytes"`
	Created    int64  `json:"created"`
	Disabled   bool   `json:"disabled"`
}

type Device struct {
	ID           string `json:"id"`
	AccountID    string `json:"-"`
	Name         string `json:"name"`
	SigningKey   string `json:"signing_key"`
	AgreementKey string `json:"agreement_key"`
	Created      int64  `json:"created"`
	LastSeen     int64  `json:"last_seen"`
	Revoked      bool   `json:"revoked"`
	// AccountDisabled is set when the owning account was disabled by an admin.
	AccountDisabled bool `json:"-"`
}

func tokenHash(token string) string {
	sum := sha256.Sum256([]byte(token))
	return hex.EncodeToString(sum[:])
}

func (s *Store) CreateAccount(ctx context.Context, name string, quota int64) (Account, error) {
	account := Account{ID: ids.New(), Name: name, QuotaBytes: quota, Created: s.now()}
	_, err := s.write.ExecContext(ctx,
		`INSERT INTO accounts (id, name, quota_bytes, created) VALUES (?, ?, ?, ?)`,
		account.ID, account.Name, account.QuotaBytes, account.Created)
	return account, err
}

func (s *Store) Accounts(ctx context.Context) ([]Account, error) {
	rows, err := s.read.QueryContext(ctx,
		`SELECT id, name, quota_bytes, used_bytes, created, disabled FROM accounts ORDER BY created`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Account
	for rows.Next() {
		var a Account
		if err := rows.Scan(&a.ID, &a.Name, &a.QuotaBytes, &a.UsedBytes, &a.Created, &a.Disabled); err != nil {
			return nil, err
		}
		out = append(out, a)
	}
	return out, rows.Err()
}

func (s *Store) Account(ctx context.Context, id string) (Account, error) {
	var a Account
	err := s.read.QueryRowContext(ctx,
		`SELECT id, name, quota_bytes, used_bytes, created, disabled FROM accounts WHERE id = ?`, id).
		Scan(&a.ID, &a.Name, &a.QuotaBytes, &a.UsedBytes, &a.Created, &a.Disabled)
	if errors.Is(err, sql.ErrNoRows) {
		return a, ErrNotFound
	}
	return a, err
}

func (s *Store) SetAccountQuota(ctx context.Context, id string, quota int64) error {
	return expectOne(s.write.ExecContext(ctx, `UPDATE accounts SET quota_bytes = ? WHERE id = ?`, quota, id))
}

func (s *Store) SetAccountDisabled(ctx context.Context, id string, disabled bool) error {
	return expectOne(s.write.ExecContext(ctx, `UPDATE accounts SET disabled = ? WHERE id = ?`, disabled, id))
}

// IssueToken creates a single-use enrollment token. Only its hash is stored.
func (s *Store) IssueToken(ctx context.Context, accountID, issuedBy string, ttl time.Duration) (string, error) {
	token := ids.Token()
	now := s.now()
	err := s.tx(ctx, func(tx *sql.Tx) error {
		var disabled bool
		err := tx.QueryRowContext(ctx, `SELECT disabled FROM accounts WHERE id = ?`, accountID).Scan(&disabled)
		if errors.Is(err, sql.ErrNoRows) || disabled {
			return ErrNotFound
		}
		if err != nil {
			return err
		}
		_, err = tx.ExecContext(ctx,
			`INSERT INTO enrollment_tokens (hash, account_id, issued_by, created, expires) VALUES (?, ?, ?, ?, ?)`,
			tokenHash(token), accountID, issuedBy, now, now+int64(ttl/time.Second))
		return err
	})
	return token, err
}

// Enroll redeems a token and registers a device with its public keys. Until the
// token expires, the same keys may recover the original active device on retry.
func (s *Store) Enroll(ctx context.Context, token, name, signingKey, agreementKey string) (Device, error) {
	now := s.now()
	device := Device{
		ID: ids.New(), Name: name, SigningKey: signingKey, AgreementKey: agreementKey,
		Created: now, LastSeen: now,
	}
	err := s.tx(ctx, func(tx *sql.Tx) error {
		var expires int64
		var usedBy sql.NullString
		var disabled bool
		err := tx.QueryRowContext(ctx, `
			SELECT t.account_id, t.expires, t.used_by, a.disabled
			FROM enrollment_tokens t JOIN accounts a ON a.id = t.account_id
			WHERE t.hash = ?`, tokenHash(token)).Scan(&device.AccountID, &expires, &usedBy, &disabled)
		if errors.Is(err, sql.ErrNoRows) {
			return ErrInvalidToken
		}
		if err != nil {
			return err
		}
		if expires < now || disabled {
			return ErrInvalidToken
		}
		if usedBy.Valid {
			// A response may have been lost after the original transaction committed.
			// Only the device that redeemed this token can recover that result.
			existing, err := scanDevice(tx.QueryRowContext(ctx,
				`SELECT `+deviceColumns+` FROM devices d JOIN accounts a ON a.id = d.account_id
				 WHERE d.id = ? AND d.account_id = ?`, usedBy.String, device.AccountID))
			if errors.Is(err, sql.ErrNoRows) {
				return ErrInvalidToken
			}
			if err != nil {
				return err
			}
			if existing.Revoked || existing.AccountDisabled ||
				existing.SigningKey != signingKey || existing.AgreementKey != agreementKey {
				return ErrInvalidToken
			}
			device = existing
			return nil
		}
		var existing int
		if err := tx.QueryRowContext(ctx, `SELECT COUNT(*) FROM devices WHERE signing_key = ?`, signingKey).Scan(&existing); err != nil {
			return err
		}
		if existing > 0 {
			return ErrExists
		}
		if _, err := tx.ExecContext(ctx, `
			INSERT INTO devices (id, account_id, name, signing_key, agreement_key, created, last_seen)
			VALUES (?, ?, ?, ?, ?, ?, ?)`,
			device.ID, device.AccountID, device.Name, device.SigningKey, device.AgreementKey, now, now); err != nil {
			return err
		}
		_, err = tx.ExecContext(ctx,
			`UPDATE enrollment_tokens SET used_by = ?, used_at = ? WHERE hash = ?`, device.ID, now, tokenHash(token))
		return err
	})
	return device, err
}

const deviceColumns = `d.id, d.account_id, d.name, d.signing_key, d.agreement_key, d.created, d.last_seen,
	d.revoked_at IS NOT NULL, a.disabled`

func scanDevice(row interface{ Scan(...any) error }) (Device, error) {
	var d Device
	err := row.Scan(&d.ID, &d.AccountID, &d.Name, &d.SigningKey, &d.AgreementKey, &d.Created, &d.LastSeen,
		&d.Revoked, &d.AccountDisabled)
	return d, err
}

func (s *Store) Device(ctx context.Context, id string) (Device, error) {
	d, err := scanDevice(s.read.QueryRowContext(ctx,
		`SELECT `+deviceColumns+` FROM devices d JOIN accounts a ON a.id = d.account_id WHERE d.id = ?`, id))
	if errors.Is(err, sql.ErrNoRows) {
		return d, ErrNotFound
	}
	return d, err
}

func (s *Store) Devices(ctx context.Context, accountID string) ([]Device, error) {
	rows, err := s.read.QueryContext(ctx,
		`SELECT `+deviceColumns+` FROM devices d JOIN accounts a ON a.id = d.account_id
		 WHERE d.account_id = ? ORDER BY d.created`, accountID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Device
	for rows.Next() {
		d, err := scanDevice(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, d)
	}
	return out, rows.Err()
}

func (s *Store) TouchDevice(ctx context.Context, id string) error {
	_, err := s.write.ExecContext(ctx, `UPDATE devices SET last_seen = ? WHERE id = ?`, s.now(), id)
	return err
}

// RevokeDevice blocks a device immediately and removes its wrapped keyrings
// and pairing requests. Revoking is permanent; the device must re-enroll.
func (s *Store) RevokeDevice(ctx context.Context, accountID, deviceID, by string) error {
	return s.tx(ctx, func(tx *sql.Tx) error {
		res, err := tx.ExecContext(ctx, `
			UPDATE devices SET revoked_at = ?, revoked_by = ?
			WHERE id = ? AND account_id = ? AND revoked_at IS NULL`, s.now(), by, deviceID, accountID)
		if err := expectOne(res, err); err != nil {
			return err
		}
		if _, err := tx.ExecContext(ctx, `
			DELETE FROM keyrings WHERE slot = ? AND vault_id IN (SELECT id FROM vaults WHERE account_id = ?)`,
			"device:"+deviceID, accountID); err != nil {
			return err
		}
		_, err = tx.ExecContext(ctx, `
			UPDATE pairings SET state = 'rejected'
			WHERE (device_id = ? OR approver_id = ?) AND state IN ('pending', 'claimed')`, deviceID, deviceID)
		return err
	})
}

func expectOne(res sql.Result, err error) error {
	if err != nil {
		return err
	}
	n, err := res.RowsAffected()
	if err != nil {
		return err
	}
	if n == 0 {
		return ErrNotFound
	}
	return nil
}
