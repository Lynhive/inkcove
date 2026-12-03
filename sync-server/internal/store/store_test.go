package store

import (
	"context"
	"crypto/sha256"
	"database/sql"
	"encoding/hex"
	"errors"
	"fmt"
	"path/filepath"
	"sync"
	"testing"
	"time"

	"mochi/sync-server/internal/ids"
)

type fixture struct {
	t       *testing.T
	s       *Store
	ctx     context.Context
	clock   time.Time
	account Account
	device  Device
	vault   string
}

func newFixture(t *testing.T) *fixture {
	t.Helper()
	ctx := context.Background()
	s, err := Open(ctx, filepath.Join(t.TempDir(), "test.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { s.Close() })
	f := &fixture{t: t, s: s, ctx: ctx, clock: time.Unix(1_800_000_000, 0)}
	s.Now = func() time.Time { return f.clock }
	if f.account, err = s.CreateAccount(ctx, "test", 0); err != nil {
		t.Fatal(err)
	}
	f.device = f.enroll("laptop")
	f.vault = ids.New()
	if _, err := s.CreateVault(ctx, f.account.ID, f.vault, f.device.ID); err != nil {
		t.Fatal(err)
	}
	return f
}

func (f *fixture) enroll(name string) Device {
	f.t.Helper()
	token, err := f.s.IssueToken(f.ctx, f.account.ID, "test", time.Hour)
	if err != nil {
		f.t.Fatal(err)
	}
	d, err := f.s.Enroll(f.ctx, token, name, ids.Token(), ids.Token())
	if err != nil {
		f.t.Fatal(err)
	}
	return d
}

func (f *fixture) chunk(content string) string {
	f.t.Helper()
	id := hexSum(content)
	if _, err := f.s.RecordChunk(f.ctx, f.account.ID, f.vault, id, int64(len(content)), hexSum("d"+content)); err != nil {
		f.t.Fatal(err)
	}
	return id
}

func hexSum(s string) string {
	sum := sha256.Sum256([]byte(s))
	return hex.EncodeToString(sum[:])
}

func entry(fileKey, parent, content string, chunks ...string) Entry {
	blob := []byte(content)
	return Entry{FileKey: fileKey, ParentRev: parent, RevID: hexSum(content), ChunkRefs: chunks, Blob: blob}
}

func (f *fixture) commit(entries ...Entry) (CommitResult, error) {
	return f.s.Commit(f.ctx, f.account.ID, f.vault, f.device.ID, ids.New(), ids.Token(), entries)
}

func (f *fixture) seq() int64 {
	vaults, err := f.s.Vaults(f.ctx, f.account.ID)
	if err != nil {
		f.t.Fatal(err)
	}
	return vaults[0].Seq
}

func TestMigrationsAreIdempotent(t *testing.T) {
	path := filepath.Join(t.TempDir(), "m.db")
	for i := 0; i < 2; i++ {
		s, err := Open(context.Background(), path)
		if err != nil {
			t.Fatal(err)
		}
		var version int
		if err := s.write.QueryRow(`SELECT MAX(version) FROM schema_migrations`).Scan(&version); err != nil {
			t.Fatal(err)
		}
		if version != SchemaVersion() {
			t.Fatalf("version %d", version)
		}
		s.Close()
	}
}

func TestNewerSchemaIsRefused(t *testing.T) {
	path := filepath.Join(t.TempDir(), "m.db")
	s, err := Open(context.Background(), path)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := s.write.Exec(`INSERT INTO schema_migrations VALUES (999, 0)`); err != nil {
		t.Fatal(err)
	}
	s.Close()
	if _, err := Open(context.Background(), path); err == nil {
		t.Fatal("a database from a newer server must not be opened")
	}
}

func TestEnrollmentTokensAreSingleUseAndExpire(t *testing.T) {
	f := newFixture(t)
	token, err := f.s.IssueToken(f.ctx, f.account.ID, "test", time.Hour)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := f.s.Enroll(f.ctx, token, "a", ids.Token(), ids.Token()); err != nil {
		t.Fatal(err)
	}
	if _, err := f.s.Enroll(f.ctx, token, "b", ids.Token(), ids.Token()); !errors.Is(err, ErrInvalidToken) {
		t.Fatalf("reused token: %v", err)
	}
	expiring, _ := f.s.IssueToken(f.ctx, f.account.ID, "test", time.Hour)
	f.clock = f.clock.Add(2 * time.Hour)
	if _, err := f.s.Enroll(f.ctx, expiring, "c", ids.Token(), ids.Token()); !errors.Is(err, ErrInvalidToken) {
		t.Fatalf("expired token: %v", err)
	}
	if _, err := f.s.Enroll(f.ctx, ids.Token(), "d", ids.Token(), ids.Token()); !errors.Is(err, ErrInvalidToken) {
		t.Fatalf("unknown token: %v", err)
	}
	disabled, _ := f.s.IssueToken(f.ctx, f.account.ID, "test", time.Hour)
	if err := f.s.SetAccountDisabled(f.ctx, f.account.ID, true); err != nil {
		t.Fatal(err)
	}
	if _, err := f.s.Enroll(f.ctx, disabled, "e", ids.Token(), ids.Token()); !errors.Is(err, ErrInvalidToken) {
		t.Fatalf("disabled account: %v", err)
	}
	// The same signing key cannot be registered twice.
	if err := f.s.SetAccountDisabled(f.ctx, f.account.ID, false); err != nil {
		t.Fatal(err)
	}
	again, _ := f.s.IssueToken(f.ctx, f.account.ID, "test", time.Hour)
	if _, err := f.s.Enroll(f.ctx, again, "f", f.device.SigningKey, ids.Token()); !errors.Is(err, ErrExists) {
		t.Fatalf("duplicate key: %v", err)
	}
}

func TestEnrollmentRetryRecoversOriginalDeviceUntilTokenExpiry(t *testing.T) {
	f := newFixture(t)
	token, err := f.s.IssueToken(f.ctx, f.account.ID, "test", time.Hour)
	if err != nil {
		t.Fatal(err)
	}
	signing, agreement := ids.Token(), ids.Token()
	first, err := f.s.Enroll(f.ctx, token, "original", signing, agreement)
	if err != nil {
		t.Fatal(err)
	}
	// The retry must not rename the device, refresh its timestamps, or extend
	// the token's lifetime, including at the original expiry boundary.
	f.clock = f.clock.Add(time.Hour)
	again, err := f.s.Enroll(f.ctx, token, "renamed", signing, agreement)
	if err != nil || again != first {
		t.Fatalf("retry must return the existing device: got %+v, err %v; want %+v", again, err, first)
	}
	stored, err := f.s.Device(f.ctx, first.ID)
	if err != nil || stored != first {
		t.Fatalf("retry changed device: %+v, %v", stored, err)
	}
	var usedAt, expires int64
	if err := f.s.read.QueryRowContext(f.ctx,
		`SELECT used_at, expires FROM enrollment_tokens WHERE hash = ?`, tokenHash(token)).Scan(&usedAt, &expires); err != nil {
		t.Fatal(err)
	}
	if usedAt != first.Created || expires != first.Created+3600 {
		t.Fatalf("retry changed token lifetime: used_at=%d expires=%d", usedAt, expires)
	}
	f.clock = f.clock.Add(time.Second)
	if _, err := f.s.Enroll(f.ctx, token, "original", signing, agreement); !errors.Is(err, ErrInvalidToken) {
		t.Fatalf("retry after expiry: %v", err)
	}
}

func TestEnrollmentRetryRejectsDifferentKeysAndInactiveDevices(t *testing.T) {
	for _, tc := range []struct {
		name   string
		change func(*fixture, Device, *string, *string)
	}{
		{"different signing key", func(_ *fixture, _ Device, signing, _ *string) { *signing = ids.Token() }},
		{"different agreement key", func(_ *fixture, _ Device, _, agreement *string) { *agreement = ids.Token() }},
		{"revoked device", func(f *fixture, d Device, _, _ *string) {
			if err := f.s.RevokeDevice(f.ctx, f.account.ID, d.ID, "test"); err != nil {
				f.t.Fatal(err)
			}
		}},
		{"disabled account", func(f *fixture, _ Device, _, _ *string) {
			if err := f.s.SetAccountDisabled(f.ctx, f.account.ID, true); err != nil {
				f.t.Fatal(err)
			}
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := newFixture(t)
			token, err := f.s.IssueToken(f.ctx, f.account.ID, "test", time.Hour)
			if err != nil {
				t.Fatal(err)
			}
			signing, agreement := ids.Token(), ids.Token()
			d, err := f.s.Enroll(f.ctx, token, "original", signing, agreement)
			if err != nil {
				t.Fatal(err)
			}
			tc.change(f, d, &signing, &agreement)
			if _, err := f.s.Enroll(f.ctx, token, "retry", signing, agreement); !errors.Is(err, ErrInvalidToken) {
				t.Fatalf("retry must fail: %v", err)
			}
			devices, err := f.s.Devices(f.ctx, f.account.ID)
			if err != nil || len(devices) != 2 {
				t.Fatalf("retry created another device: %+v, %v", devices, err)
			}
		})
	}
}

func TestEnrollmentRetryRequiresOriginalToken(t *testing.T) {
	f := newFixture(t)
	token, err := f.s.IssueToken(f.ctx, f.account.ID, "test", time.Hour)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := f.s.Enroll(f.ctx, token, "retry", f.device.SigningKey, f.device.AgreementKey); !errors.Is(err, ErrExists) {
		t.Fatalf("same keys with a fresh token must not recover another enrollment: %v", err)
	}
	// A failed duplicate key attempt must leave the fresh token available.
	if _, err := f.s.Enroll(f.ctx, token, "new device", ids.Token(), ids.Token()); err != nil {
		t.Fatalf("duplicate key attempt consumed the token: %v", err)
	}
}

func TestConcurrentEnrollmentRetriesRegisterOneDevice(t *testing.T) {
	f := newFixture(t)
	token, err := f.s.IssueToken(f.ctx, f.account.ID, "test", time.Hour)
	if err != nil {
		t.Fatal(err)
	}
	signing, agreement := ids.Token(), ids.Token()
	type result struct {
		device Device
		err    error
	}
	results := make(chan result, 8)
	for i := 0; i < cap(results); i++ {
		go func() {
			d, err := f.s.Enroll(f.ctx, token, "same device", signing, agreement)
			results <- result{d, err}
		}()
	}
	var first Device
	for i := 0; i < cap(results); i++ {
		r := <-results
		if r.err != nil {
			t.Fatalf("concurrent retry: %v", r.err)
		}
		if first.ID == "" {
			first = r.device
		} else if r.device != first {
			t.Fatalf("concurrent retry returned different device: %+v, want %+v", r.device, first)
		}
	}
	devices, err := f.s.Devices(f.ctx, f.account.ID)
	if err != nil || len(devices) != 2 {
		t.Fatalf("concurrent retries created more devices: %+v, %v", devices, err)
	}
}

func TestEnrollmentRetrySurvivesStoreReopen(t *testing.T) {
	f := newFixture(t)
	token, err := f.s.IssueToken(f.ctx, f.account.ID, "test", time.Hour)
	if err != nil {
		t.Fatal(err)
	}
	first, err := f.s.Enroll(f.ctx, token, "original", ids.Token(), ids.Token())
	if err != nil {
		t.Fatal(err)
	}
	var seq int
	var name, path string
	if err := f.s.read.QueryRowContext(f.ctx, `PRAGMA database_list`).Scan(&seq, &name, &path); err != nil {
		t.Fatal(err)
	}
	if err := f.s.Close(); err != nil {
		t.Fatal(err)
	}
	reopened, err := Open(f.ctx, path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { reopened.Close() })
	reopened.Now = func() time.Time { return f.clock }
	again, err := reopened.Enroll(f.ctx, token, "original", first.SigningKey, first.AgreementKey)
	if err != nil || again != first {
		t.Fatalf("retry after reopening: %+v, %v; want %+v", again, err, first)
	}
}

func TestCommitCompareAndSwap(t *testing.T) {
	f := newFixture(t)
	c1 := f.chunk("hello")
	fileA, fileB := ids.Token(), ids.Token()
	r1, err := f.commit(entry(fileA, "", "a1", c1), entry(fileB, "", "b1"))
	if err != nil || r1.Seq != 1 {
		t.Fatalf("create: %v %+v", err, r1)
	}
	if _, err := f.commit(entry(fileA, hexSum("a1"), "a2", c1)); err != nil {
		t.Fatalf("update from head: %v", err)
	}
	// Stale parent: the whole commit is rejected, including the valid entry.
	_, err = f.commit(entry(fileB, hexSum("b1"), "b2"), entry(fileA, hexSum("a1"), "a3"))
	var conflict *ConflictError
	if !errors.As(err, &conflict) || len(conflict.Conflicts) != 1 ||
		conflict.Conflicts[0].FileKey != fileA || conflict.Conflicts[0].Head != hexSum("a2") {
		t.Fatalf("stale parent: %v", err)
	}
	if f.seq() != 2 {
		t.Fatalf("a rejected commit must not consume a sequence number, got %d", f.seq())
	}
	history, _ := f.s.History(f.ctx, f.vault, fileB, 0, 10)
	if len(history) != 1 {
		t.Fatal("rejected commit must not apply any entry")
	}
	// Creating a file that already exists is a conflict too.
	if _, err := f.commit(entry(fileB, "", "b-again")); !errors.As(err, &conflict) {
		t.Fatalf("create over existing: %v", err)
	}
}

func TestCommitsAreIdempotentByCommitID(t *testing.T) {
	f := newFixture(t)
	file := ids.Token()
	commitID, hash := ids.New(), ids.Token()
	first, err := f.s.Commit(f.ctx, f.account.ID, f.vault, f.device.ID, commitID, hash, []Entry{entry(file, "", "v1")})
	if err != nil {
		t.Fatal(err)
	}
	again, err := f.s.Commit(f.ctx, f.account.ID, f.vault, f.device.ID, commitID, hash, []Entry{entry(file, "", "v1")})
	if err != nil || !again.Replayed || again.Seq != first.Seq {
		t.Fatalf("retry must return the original result: %v %+v", err, again)
	}
	if _, err := f.s.Commit(f.ctx, f.account.ID, f.vault, f.device.ID, commitID, ids.Token(), []Entry{entry(file, "", "v2")}); !errors.Is(err, ErrCommitIDReused) {
		t.Fatalf("different body under the same id: %v", err)
	}
	if f.seq() != 1 {
		t.Fatal("retries must not create new commits")
	}
}

func TestCommitRequiresUploadedChunksAndQuota(t *testing.T) {
	f := newFixture(t)
	missing := hexSum("never uploaded")
	present := f.chunk("present")
	_, err := f.commit(entry(ids.Token(), "", "x", present, missing))
	var mc *MissingChunksError
	if !errors.As(err, &mc) || len(mc.IDs) != 1 || mc.IDs[0] != missing {
		t.Fatalf("missing chunk: %v", err)
	}
	if f.seq() != 0 {
		t.Fatal("failed commit changed the sequence")
	}
	account, _ := f.s.Account(f.ctx, f.account.ID)
	if err := f.s.SetAccountQuota(f.ctx, f.account.ID, account.UsedBytes+10); err != nil {
		t.Fatal(err)
	}
	if _, err := f.commit(entry(ids.Token(), "", "this revision blob is longer than ten bytes")); !errors.Is(err, ErrQuota) {
		t.Fatalf("quota: %v", err)
	}
	if _, err := f.s.RecordChunk(f.ctx, f.account.ID, f.vault, hexSum("big"), 100, "d"); !errors.Is(err, ErrQuota) {
		t.Fatalf("chunk quota: %v", err)
	}
}

func TestConcurrentCommitsToOneFileHaveExactlyOneWinner(t *testing.T) {
	f := newFixture(t)
	file := ids.Token()
	if _, err := f.commit(entry(file, "", "base")); err != nil {
		t.Fatal(err)
	}
	const writers = 16
	var wg sync.WaitGroup
	results := make(chan error, writers)
	for i := 0; i < writers; i++ {
		wg.Add(1)
		go func(i int) {
			defer wg.Done()
			_, err := f.commit(entry(file, hexSum("base"), fmt.Sprintf("edit %d", i)))
			results <- err
		}(i)
	}
	wg.Wait()
	close(results)
	wins := 0
	for err := range results {
		var conflict *ConflictError
		switch {
		case err == nil:
			wins++
		case errors.As(err, &conflict):
		default:
			t.Fatalf("unexpected error: %v", err)
		}
	}
	if wins != 1 || f.seq() != 2 {
		t.Fatalf("wins=%d seq=%d", wins, f.seq())
	}
}

func TestSequenceIsGapFreeUnderConcurrentWriters(t *testing.T) {
	f := newFixture(t)
	var wg sync.WaitGroup
	for i := 0; i < 20; i++ {
		wg.Add(1)
		go func(i int) {
			defer wg.Done()
			if _, err := f.commit(entry(ids.Token(), "", fmt.Sprintf("file %d", i))); err != nil {
				t.Error(err)
			}
		}(i)
	}
	wg.Wait()
	feed, err := f.s.Changes(f.ctx, f.vault, 0, 1000)
	if err != nil {
		t.Fatal(err)
	}
	for i, c := range feed.Changes {
		if c.Seq != int64(i+1) {
			t.Fatalf("change %d has seq %d", i, c.Seq)
		}
	}
	if feed.Next != 20 || feed.More {
		t.Fatalf("next=%d more=%v", feed.Next, feed.More)
	}
}

func TestChangeFeedPagesNeverSplitACommit(t *testing.T) {
	f := newFixture(t)
	for i := 0; i < 3; i++ {
		if _, err := f.commit(entry(ids.Token(), "", fmt.Sprintf("single %d", i))); err != nil {
			t.Fatal(err)
		}
	}
	var multi []Entry
	for i := 0; i < 5; i++ {
		multi = append(multi, entry(ids.Token(), "", fmt.Sprintf("multi %d", i)))
	}
	if _, err := f.commit(multi...); err != nil {
		t.Fatal(err)
	}
	if _, err := f.commit(entry(ids.Token(), "", "last")); err != nil {
		t.Fatal(err)
	}
	page, err := f.s.Changes(f.ctx, f.vault, 0, 4)
	if err != nil {
		t.Fatal(err)
	}
	if len(page.Changes) != 8 || page.Next != 4 || !page.More {
		t.Fatalf("page included %d changes next=%d more=%v", len(page.Changes), page.Next, page.More)
	}
	rest, _ := f.s.Changes(f.ctx, f.vault, page.Next, 4)
	if len(rest.Changes) != 1 || rest.Next != 5 || rest.More {
		t.Fatalf("rest %+v", rest)
	}
	empty, _ := f.s.Changes(f.ctx, f.vault, 5, 4)
	if len(empty.Changes) != 0 || empty.Next != 5 {
		t.Fatalf("caught up %+v", empty)
	}
	if _, err := f.s.Changes(f.ctx, f.vault, 9, 4); !errors.Is(err, ErrCheckpointAhead) {
		t.Fatalf("a checkpoint beyond the server must be reported: %v", err)
	}
}

func TestRetentionPrunesOnlySupersededRevisionsAndGCWaitsForGrace(t *testing.T) {
	f := newFixture(t)
	shared, old := f.chunk("shared"), f.chunk("old only")
	file := ids.Token()
	if _, err := f.commit(entry(file, "", "v1", shared, old)); err != nil {
		t.Fatal(err)
	}
	if _, err := f.commit(entry(file, hexSum("v1"), "v2", shared)); err != nil {
		t.Fatal(err)
	}
	orphan := f.chunk("uploaded but never committed")

	f.clock = f.clock.Add(24 * time.Hour)
	if n, _ := f.s.PruneRevisions(f.ctx, 90*24*time.Hour, 100); n != 0 {
		t.Fatal("revisions inside the retention window were pruned")
	}
	f.clock = f.clock.Add(100 * 24 * time.Hour)
	if n, err := f.s.PruneRevisions(f.ctx, 90*24*time.Hour, 100); err != nil || n != 1 {
		t.Fatalf("pruned %d: %v", n, err)
	}
	history, _ := f.s.History(f.ctx, f.vault, file, 0, 10)
	if len(history) != 1 || history[0].RevID != hexSum("v2") {
		t.Fatal("the head revision must survive retention")
	}
	// "old only" just lost its last reference: it waits for the grace period.
	victims, err := f.s.CollectChunks(f.ctx, 7*24*time.Hour, 100)
	if err != nil || len(victims) != 1 || victims[0].ID != orphan {
		t.Fatalf("victims %+v %v", victims, err)
	}
	f.clock = f.clock.Add(8 * 24 * time.Hour)
	victims, _ = f.s.CollectChunks(f.ctx, 7*24*time.Hour, 100)
	if len(victims) != 1 || victims[0].ID != old {
		t.Fatalf("victims %+v", victims)
	}
	if _, err := f.s.Chunk(f.ctx, f.vault, shared); err != nil {
		t.Fatal("referenced chunk was collected")
	}
	refs, usage, err := f.s.RepairCounters(f.ctx, false)
	if err != nil || refs != 0 || usage != 0 {
		t.Fatalf("counters drifted: refs=%d usage=%d err=%v", refs, usage, err)
	}
}

func TestMissingCheckRenewsGraceOfUnreferencedChunks(t *testing.T) {
	f := newFixture(t)
	c := f.chunk("pending upload")
	referenced := f.chunk("committed chunk")
	if _, err := f.commit(entry(ids.Token(), "", "rev1", referenced)); err != nil {
		t.Fatal(err)
	}
	f.clock = f.clock.Add(6 * 24 * time.Hour)
	absent := hexSum("absent")
	missing, err := f.s.MissingChunks(f.ctx, f.vault, []string{c, referenced, absent})
	if err != nil || len(missing) != 1 || missing[0] != absent {
		t.Fatalf("missing %v %v", missing, err)
	}
	var refZero sql.NullInt64
	if err := f.s.read.QueryRowContext(f.ctx, `SELECT zero_since FROM chunks WHERE vault_id = ? AND id = ?`, f.vault, referenced).Scan(&refZero); err != nil {
		t.Fatal(err)
	}
	if refZero.Valid {
		t.Fatalf("referenced chunk must keep zero_since NULL, got %+v", refZero)
	}
	f.clock = f.clock.Add(2 * 24 * time.Hour)
	if victims, _ := f.s.CollectChunks(f.ctx, 7*24*time.Hour, 100); len(victims) != 0 {
		t.Fatal("a chunk a client was just told exists must not be collected")
	}
}

func TestKeyringGenerationsAndDeviceSlots(t *testing.T) {
	f := newFixture(t)
	slot := "device:" + f.device.ID
	gens, err := f.s.WriteKeyrings(f.ctx, f.account.ID, f.vault, f.device.ID, []KeyringWrite{
		{Slot: slot, Blob: []byte("wrapped"), Expected: 0},
		{Slot: "recovery", Blob: []byte("recovery"), Expected: 0},
	})
	if err != nil || gens[slot] != 1 {
		t.Fatalf("%v %v", gens, err)
	}
	_, err = f.s.WriteKeyrings(f.ctx, f.account.ID, f.vault, f.device.ID, []KeyringWrite{
		{Slot: "recovery", Blob: []byte("new"), Expected: 1},
		{Slot: slot, Blob: []byte("stale"), Expected: 0},
	})
	var gen *GenerationError
	if !errors.As(err, &gen) || gen.Current[slot] != 1 {
		t.Fatalf("stale write: %v", err)
	}
	if k, _ := f.s.Keyring(f.ctx, f.vault, "recovery"); string(k.Blob) != "recovery" {
		t.Fatal("a rejected batch must not apply any write")
	}
	if _, err := f.s.WriteKeyrings(f.ctx, f.account.ID, f.vault, f.device.ID, []KeyringWrite{
		{Slot: "device:" + ids.New(), Blob: []byte("x")},
	}); !errors.Is(err, ErrInvalid) {
		t.Fatalf("keyrings may only be wrapped for active devices of the account: %v", err)
	}
	other := f.enroll("phone")
	if err := f.s.RevokeDevice(f.ctx, f.account.ID, other.ID, f.device.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := f.s.WriteKeyrings(f.ctx, f.account.ID, f.vault, f.device.ID, []KeyringWrite{
		{Slot: "device:" + other.ID, Blob: []byte("x")},
	}); !errors.Is(err, ErrInvalid) {
		t.Fatal("revoked devices cannot receive keyrings")
	}
	if err := f.s.RevokeDevice(f.ctx, f.account.ID, f.device.ID, "admin"); err != nil {
		t.Fatal(err)
	}
	if _, err := f.s.Keyring(f.ctx, f.vault, slot); !errors.Is(err, ErrNotFound) {
		t.Fatal("revocation must delete the device's wrapped keyring")
	}
}

func TestPairingFlow(t *testing.T) {
	f := newFixture(t)
	phone := f.enroll("phone")
	id, err := f.s.CreatePairing(f.ctx, f.vault, phone.ID, 10*time.Minute)
	if err != nil {
		t.Fatal(err)
	}
	if err := f.s.AdvancePairing(f.ctx, f.vault, id, phone.ID, PairingClaimed); !errors.Is(err, ErrInvalid) {
		t.Fatal("a device cannot approve its own pairing")
	}
	if err := f.s.AdvancePairing(f.ctx, f.vault, id, f.device.ID, PairingClaimed); err != nil {
		t.Fatal(err)
	}
	p, _ := f.s.Pairing(f.ctx, f.vault, id)
	if p.State != PairingClaimed || p.Approver == nil || p.Approver.SigningKey != f.device.SigningKey {
		t.Fatalf("claimed pairing exposes the approver keys for the SAS: %+v", p)
	}
	if err := f.s.AdvancePairing(f.ctx, f.vault, id, f.device.ID, PairingApproved); !errors.Is(err, ErrInvalid) {
		t.Fatal("approval requires the wrapped keyring to exist")
	}
	if _, err := f.s.WriteKeyrings(f.ctx, f.account.ID, f.vault, f.device.ID, []KeyringWrite{
		{Slot: "device:" + phone.ID, Blob: []byte("wrapped for phone")},
	}); err != nil {
		t.Fatal(err)
	}
	if err := f.s.AdvancePairing(f.ctx, f.vault, id, f.device.ID, PairingApproved); err != nil {
		t.Fatal(err)
	}
	expired, _ := f.s.CreatePairing(f.ctx, f.vault, phone.ID, time.Minute)
	f.clock = f.clock.Add(2 * time.Minute)
	if p, _ := f.s.Pairing(f.ctx, f.vault, expired); p.State != PairingRejected {
		t.Fatal("expired pairings read as rejected")
	}
	for i := 0; i < maxOpenPairings; i++ {
		if _, err := f.s.CreatePairing(f.ctx, f.vault, phone.ID, time.Minute); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := f.s.CreatePairing(f.ctx, f.vault, phone.ID, time.Minute); !errors.Is(err, ErrTooMany) {
		t.Fatal("open pairing requests are bounded")
	}
}

func TestVaultOwnershipIsAccountScoped(t *testing.T) {
	f := newFixture(t)
	other, _ := f.s.CreateAccount(f.ctx, "other", 0)
	if err := f.s.VaultOwned(f.ctx, other.ID, f.vault); !errors.Is(err, ErrNotFound) {
		t.Fatal("another account must not see the vault")
	}
	if _, err := f.s.CreateVault(f.ctx, other.ID, f.vault, "x"); !errors.Is(err, ErrExists) {
		t.Fatal("vault ids are unique")
	}
}

func TestBackupProducesAnOpenableSnapshot(t *testing.T) {
	f := newFixture(t)
	if _, err := f.commit(entry(ids.Token(), "", "content")); err != nil {
		t.Fatal(err)
	}
	out := filepath.Join(t.TempDir(), "backup.db")
	if err := f.s.Backup(f.ctx, out); err != nil {
		t.Fatal(err)
	}
	restored, err := Open(f.ctx, out)
	if err != nil {
		t.Fatal(err)
	}
	defer restored.Close()
	feed, err := restored.Changes(f.ctx, f.vault, 0, 10)
	if err != nil || len(feed.Changes) != 1 {
		t.Fatalf("restored feed %+v %v", feed, err)
	}
}

func TestChangesAndHistoryByteBudgetPagination(t *testing.T) {
	f := newFixture(t)
	f.s.MaxPageBytes = 250

	makeEntry := func(fileKey, parent string, size int, tag byte) Entry {
		blob := make([]byte, size)
		for i := range blob {
			blob[i] = tag
		}
		sum := sha256.Sum256(blob)
		return Entry{FileKey: fileKey, ParentRev: parent, RevID: hex.EncodeToString(sum[:]), Blob: blob}
	}

	// Commit 1: single 200B revision.
	if _, err := f.commit(makeEntry(ids.Token(), "", 200, 'a')); err != nil {
		t.Fatal(err)
	}
	// Commit 2: two 100B revisions (200B total, must never be split).
	if _, err := f.commit(makeEntry(ids.Token(), "", 100, 'b'), makeEntry(ids.Token(), "", 100, 'c')); err != nil {
		t.Fatal(err)
	}
	// Commit 3: single 300B revision (exceeds 250B budget, must still make progress).
	if _, err := f.commit(makeEntry(ids.Token(), "", 300, 'd')); err != nil {
		t.Fatal(err)
	}
	// Commit 4: single 50B revision.
	if _, err := f.commit(makeEntry(ids.Token(), "", 50, 'e')); err != nil {
		t.Fatal(err)
	}

	p1, err := f.s.Changes(f.ctx, f.vault, 0, 100)
	if err != nil || len(p1.Changes) != 1 || p1.Next != 1 || !p1.More {
		t.Fatalf("page 1: %+v err=%v", p1, err)
	}
	p2, err := f.s.Changes(f.ctx, f.vault, p1.Next, 100)
	if err != nil || len(p2.Changes) != 2 || p2.Next != 2 || !p2.More {
		t.Fatalf("page 2 (unsplit commit 2): %+v err=%v", p2, err)
	}
	p3, err := f.s.Changes(f.ctx, f.vault, p2.Next, 100)
	if err != nil || len(p3.Changes) != 1 || p3.Next != 3 || !p3.More {
		t.Fatalf("page 3 (oversized commit makes progress): %+v err=%v", p3, err)
	}
	p4, err := f.s.Changes(f.ctx, f.vault, p3.Next, 100)
	if err != nil || len(p4.Changes) != 1 || p4.Next != 4 || p4.More {
		t.Fatalf("page 4 (final): %+v err=%v", p4, err)
	}

	// History also enforces byte budget while always returning at least 1 revision.
	file := ids.Token()
	r1 := makeEntry(file, "", 200, '1')
	r2 := makeEntry(file, r1.RevID, 200, '2')
	r3 := makeEntry(file, r2.RevID, 300, '3')
	for _, r := range []Entry{r1, r2, r3} {
		if _, err := f.commit(r); err != nil {
			t.Fatal(err)
		}
	}
	h1, err := f.s.History(f.ctx, f.vault, file, 0, 10)
	if err != nil || len(h1) != 1 || h1[0].RevID != r3.RevID {
		t.Fatalf("history page 1: %+v err=%v", h1, err)
	}
	h2, err := f.s.History(f.ctx, f.vault, file, h1[0].Seq, 10)
	if err != nil || len(h2) != 1 || h2[0].RevID != r2.RevID {
		t.Fatalf("history page 2: %+v err=%v", h2, err)
	}
	h3, err := f.s.History(f.ctx, f.vault, file, h2[0].Seq, 10)
	if err != nil || len(h3) != 1 || h3[0].RevID != r1.RevID {
		t.Fatalf("history page 3: %+v err=%v", h3, err)
	}
}

func TestRecordChunkAndRenewChunkGracePreserveUnreferencedChunk(t *testing.T) {
	f := newFixture(t)
	c1 := f.chunk("re-recorded")
	c2 := f.chunk("renewed")
	f.clock = f.clock.Add(6 * 24 * time.Hour)

	created, err := f.s.RecordChunk(f.ctx, f.account.ID, f.vault, c1, 11, hexSum("dc1"))
	if err != nil || created {
		t.Fatalf("idempotent RecordChunk: created=%v err=%v", created, err)
	}
	exists, err := f.s.RenewChunkGrace(f.ctx, f.vault, c2)
	if err != nil || !exists {
		t.Fatalf("RenewChunkGrace: exists=%v err=%v", exists, err)
	}

	f.clock = f.clock.Add(2 * 24 * time.Hour)
	victims, err := f.s.CollectChunks(f.ctx, 7*24*time.Hour, 100)
	if err != nil || len(victims) != 0 {
		t.Fatalf("renewed chunks must not be collected: victims=%+v err=%v", victims, err)
	}
}

func TestCreateVaultEnforcesLimitAtomically(t *testing.T) {
	f := newFixture(t)
	// Fixture already created 1 vault. Try to create 70 more concurrently.
	const attempts = 70
	var wg sync.WaitGroup
	errs := make(chan error, attempts)
	for i := 0; i < attempts; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			_, err := f.s.CreateVault(f.ctx, f.account.ID, ids.New(), f.device.ID)
			errs <- err
		}()
	}
	wg.Wait()
	close(errs)

	created, limitErrs := 0, 0
	for err := range errs {
		switch {
		case err == nil:
			created++
		case errors.Is(err, ErrVaultLimit):
			limitErrs++
		default:
			t.Fatalf("unexpected error: %v", err)
		}
	}
	if created != MaxVaultsPerAccount-1 || limitErrs != attempts-(MaxVaultsPerAccount-1) {
		t.Fatalf("created=%d limitErrs=%d, want %d and %d", created, limitErrs, MaxVaultsPerAccount-1, attempts-(MaxVaultsPerAccount-1))
	}
	vaults, err := f.s.Vaults(f.ctx, f.account.ID)
	if err != nil || len(vaults) != MaxVaultsPerAccount {
		t.Fatalf("total vaults=%d err=%v", len(vaults), err)
	}
}
