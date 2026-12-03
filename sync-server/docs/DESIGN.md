# Inkcove Cloud Sync — Design and Implementation Plan

Design direction approved on 2026-10-18. This document records the architecture, data model, security model and milestones. See `PROTOCOL.md` for the wire contract and `DEPLOYMENT.md` for deployment and backups.

## 1. Goals and non-goals

Goals, in priority order:

1. **Never lose or silently overwrite user data.** Every conflict either merges
   cleanly or keeps all versions.
2. **Local-first.** Editing never waits on the network; sync is a background,
   batched, resumable process.
3. **End-to-end encryption.** The server stores ciphertext and opaque
   identifiers only. It never receives plaintext content, file names or keys.
4. **Efficiency.** Content-defined chunking, chunk-level deduplication,
   compression and batched metadata keep bandwidth, storage and request counts low.
5. **Operability.** One static Go binary, SQLite + filesystem storage, Docker
   image, structured logs, metrics, backups and documented recovery.

Non-goals for the first release: real-time collaborative editing, sharing a vault between different user accounts, web access to content, and syncing per-device internal state (see §3.3).

## 2. Design decisions

| Decision | Choice |
| --- | --- |
| Server language / location | Go, `sync-server/` |
| Key recovery | 24-word recovery key always created; optional Argon2id passphrase as a second path |
| Existing Git features | Coexist. `.mochi/git` local history keeps working; cloud sync never transfers it. The unused Git block sync in `mochi-blocks` is left unchanged |
| Client engine location | Crate `rust/crates/mochi-sync`, free of UI dependencies for cross-platform reuse |

## 3. Existing architecture and integration points

### 3.1 What the Rust client already has

- `mochi-core::watcher` reconciles raw filesystem notifications into stable
  create / modify / delete / rename events on a worker thread. Sync consumes the
  same event stream instead of adding a second watcher.
- `mochi-core::files::FileService::write_file_safe` performs temp-file + rename
  writes. Sync uses the same primitive for materializing remote content.
- `mochi-core::recovery` keeps local, content-addressed snapshots in
  `.mochi/recovery.sqlite3`. Before sync replaces a local file, it records a
  recovery snapshot, so even an incorrect merge is reversible locally.
- The app already reloads clean editor tabs on external change and keeps dirty
  buffers ("外部更新保留本地未保存文本"). Sync writes go through the same path,
  so an unsaved editor buffer is never replaced.
- AI agents, approvals, imports and base automations all modify files through
  the filesystem, so they are covered by the watcher without special hooks.

### 3.2 Risks identified during inspection

| Risk | Mitigation |
| --- | --- |
| Library paths are stored as `C:/...` and mixed separators occur | Sync identities never use OS paths; paths are normalized to `/`-separated, NFC, workspace-relative form and validated |
| Mapped folders point outside the workspace | Excluded by default; never followed by the scanner; never written outside the workspace root |
| Symlinks / junctions | Not followed. Treated as unsupported entries and reported |
| Case-insensitive file systems (Windows, macOS default) | Two remote names differing only in case are materialized with a disambiguating suffix and reported, never written over each other |
| Files being written while read | Read → hash → re-stat; if size/mtime changed during the read, retry later |
| Editor buffer dirty while remote update arrives | Existing external-change handling keeps the buffer; sync records the local file as diverged and resolves on next local save |
| `.mochi/` SQLite databases and per-device state | Never synced (§3.3) |
| Android has its own copies of `mochi-core` | Engine lives in its own crate with a narrow API (§8) |

### 3.3 What is synchronized

Synchronized: user files and folders inside the workspace's knowledge-base
libraries, subject to the device's selection, exclusion rules and size limit.

Never synchronized: `.mochi/` (indexes, Git history, recovery DB, AI session
caches, sync state itself), mapped external folders, symlinks, files over the
size limit, and OS metadata files (`Thumbs.db`, `desktop.ini`, `.DS_Store`).
Syncing selected `.mochi` data (agenda, templates) needs per-format merge rules
and is listed as future work (§12).

## 4. Synchronization architecture

### 4.1 Why not Git

Git was evaluated (the codebase already embeds `git2`). It was rejected as the
transport for cloud sync because:

- Git objects are addressed by plaintext hashes and trees expose file names;
  encrypting them breaks delta compression and still leaks structure.
- Git deltas operate on packfiles the server must read; under E2EE the server
  cannot compute or serve deltas.
- Whole-tree commits create contention: two devices editing unrelated files
  conflict at the ref level, and resolution requires full-tree merges.
- Partial (selective) checkouts and per-file size limits fight Git's
  whole-repository model.

The chosen design keeps Git's good ideas — immutable content-addressed objects,
explicit parents, offline commits — but versions **each file independently**
and encrypts everything client-side.

### 4.2 Objects

All identifiers are 32-byte values, hex-encoded on the wire.

**Chunk.** File content is split with FastCDC (min 16 KiB, average 64 KiB,
max 256 KiB). Small files are one chunk.

- `chunk_id = HMAC-SHA256(K_chunk_id, plaintext)` — keyed, so the server cannot
  confirm guesses about content.
- Stored blob: `version(1) || key_epoch(4) || nonce(24) || XChaCha20-Poly1305(
  K_chunk, compressed_or_raw(plaintext), aad = vault_id || chunk_id || flags || key_epoch )`.
- Compression (raw DEFLATE) is applied only when it saves at least 5 %.
- On download the client decrypts, decompresses, and verifies that
  `HMAC(K_chunk_id, plaintext) == chunk_id` before use.
- Dedup: identical content anywhere in the vault produces the same `chunk_id`;
  the client asks the server which ids are missing and uploads only those.

**File entry revision.** One immutable version of one file or folder.

Plaintext (inside encryption only):

```text
file_id        random 128-bit id, stable across renames and moves
parent_id      file_id of the containing folder (root = all-zero)
name           NFC string, validated (no `/`, `\`, NUL, `.`/`..`, reserved names)
kind           file | folder
deleted        bool (tombstone)
size, content_digest (keyed HMAC of the whole file), chunk_ids[]
mtime          informational only; never used for ordering
author_device  device id; created_at
```

Envelope visible to the server:

```text
file_key   = HMAC-SHA256(K_file_key, file_id)   opaque, stable per file
rev_id     = SHA-256(ciphertext)                  content address of the revision
parent_rev = rev_id this revision was based on (or empty for creation)
chunk_refs = chunk ids referenced (for GC and existence checks)
blob       = encrypted plaintext above (AEAD, aad binds vault, file_key, parent_rev)
```

Using `parent_id + name` instead of full paths makes a folder rename a single
revision, and makes moves cheap regardless of folder size.

### 4.3 Per-file linear history with server-side compare-and-swap

The server keeps exactly one head revision per `file_key`. A commit names, for
each changed file, the `parent_rev` it was based on. The server accepts the
commit **atomically** only if every `parent_rev` equals the current head;
otherwise it rejects the whole commit with the list of conflicting `file_key`s
and their current heads (HTTP 409). This gives:

- Linearizable per-file history; there are never two server-side heads.
- Atomic multi-file changes (a folder move with created children commits or
  fails as a unit).
- Conflict detection that needs no plaintext on the server.

Every accepted commit gets a server-assigned, gap-free sequence number per
vault. Clients pull with `since=<last_seq>`; the sequence is the device
checkpoint. Commits carry a client-generated `commit_id`; the server stores it
per device so retried requests (timeouts, crashes after send) are idempotent
and return the original result.

### 4.4 Client state machine

```text
             ┌──────────── backoff (exp. 5s → 30 min, jitter) ◄───────────┐
             ▼                                                            │
 Idle ──(timer / manual / connectivity)──► Pull ──► Reconcile ──► Push ───┤
  ▲                                           │          │          │     │
  └───────────────────────────────────────────┴──────────┴──────────┘ error
```

1. **Pull** — fetch changes since the checkpoint in pages; decrypt and verify;
   store new revisions in the local state DB. Content chunks are fetched only for
   files selected on this device.
2. **Reconcile** — compare three states per file: last-synced base, local disk,
   and remote head. Apply remote-only changes; queue local-only changes; resolve
   both-changed cases (§5).
3. **Push** — for queued local changes: chunk, find missing chunks (one batched
   request), upload missing chunks (packed when small), then commit. On 409,
   go back to Pull/Reconcile for the conflicting files only.

All steps are restartable: the local state DB records base revisions, the
pending queue, and the checkpoint transactionally, and every remote operation is
idempotent.

### 4.5 Scheduling (local-first, battery-aware)

- No continuous real-time sync. Default interval 5 minutes (configurable 1–240
  minutes), plus manual "Sync now".
- Local edits mark files dirty; a file is eligible for upload only after it has
  been quiet for 30 s **and** its editor tab is not dirty.
- Changes are batched per run; a run stops early when the window loses network.
- Failures back off exponentially with jitter; connectivity changes and app
  focus reset the backoff.
- Android (later milestone) uses WorkManager with unmetered/charging
  constraints configurable by the user.

### 4.6 Local state

`.mochi/sync/state.sqlite3` (per device, never synced): server/vault
configuration, checkpoint, per-file base revision + local fingerprint
(size, mtime, file id/inode where available, content digest), pending queue,
conflicts, selection rules and run history. Writes use SQLite transactions with
`synchronous=FULL` for the checkpoint and base tables.

Change detection is fingerprint-first (like a Git index): the file is hashed
only when size or mtime changed, which keeps a rescan of thousands of files
cheap.

## 5. Conflict resolution

Three-way comparison per file between **base** (last synced revision), **local**
and **remote**. Fields are merged independently: content, name, parent, deleted.

| Local | Remote | Result |
| --- | --- | --- |
| unchanged | changed | apply remote |
| changed | unchanged | push local |
| content edit | content edit (text, mergeable) | 3-way line merge; push merged result if clean |
| content edit | content edit (conflicting or binary) | keep remote at the path; write local as `name (conflict <device> <date>).ext`; record conflict |
| edit | delete | edit wins: resurrect with the edited content (push) |
| delete | edit | remote edit wins: file restored locally; user notified |
| rename/move | content edit | both applied (different fields) |
| rename A | rename B | remote wins (already committed); local name recorded in the conflict log |
| create `x` | create `x` (different file ids) | both kept; later one materialized as `x (2)`; creator device commits the rename |
| move folder into descendant (cycle) | — | detected on apply; the later move is undone and reported |
| folder delete | child created/edited remotely | folder resurrected to keep the child |

Rules that always hold:

- Excluding a folder or file on a device is never interpreted as a deletion.
- Remote content never overwrites a local file whose fingerprint differs from
  the recorded base; that case becomes a conflict.
- Before any local file is replaced, a recovery snapshot is stored.
- All resolutions are deterministic given the same inputs, so devices converge
  regardless of reconnection order.

Text merge applies to Markdown/Inkcove documents and other UTF-8 text up to
2 MiB; everything else uses the "keep both" rule.

## 6. Security model

### 6.1 Threat model

Adversaries considered: network attacker; honest-but-curious server operator;
malicious server (tampering, replay, rollback, withholding); stolen or revoked
device; malicious authenticated client of the same account; brute force against
authentication; resource-exhaustion attacks.

Out of scope: a compromised, still-enrolled device while it holds keys; traffic
analysis of sizes and timing (documented metadata leakage, §6.6).

### 6.2 Cryptographic primitives

Only established, audited algorithms via maintained libraries (RustCrypto /
dalek on the client; Go standard library and `golang.org/x/crypto` on the server):

- AEAD: XChaCha20-Poly1305 (random 192-bit nonces)
- KDF: HKDF-SHA256; passphrases: Argon2id (m = 64 MiB, t = 3, p = 1)
- MAC / keyed ids: HMAC-SHA256
- Device keys: Ed25519 (signing), X25519 (key agreement)
- Key wrapping to a device: X25519 ECDH → HKDF-SHA256 → XChaCha20-Poly1305
  with both public keys bound in the context
- Recovery key: 256 bits encoded as 24 BIP-39 words

No custom primitives.

### 6.3 Keys

```text
Vault key (per epoch, random 256-bit)
 ├─ HKDF "mochi-sync chunk"     → K_chunk
 ├─ HKDF "mochi-sync chunk-id"  → K_chunk_id   (not rotated; keeps dedup stable)
 ├─ HKDF "mochi-sync meta"      → K_meta
 └─ HKDF "mochi-sync file-key"  → K_file_key   (not rotated)
```

The keyring (all epochs) is stored on the server only in wrapped form:
once per device (to its X25519 key), once under the recovery key, and
optionally once under the passphrase-derived key.

Authentication credentials are entirely separate: device Ed25519 keys and a
one-time enrollment token. The server can authenticate a device without being
able to decrypt anything.

Device private keys are stored protected by the OS (Windows DPAPI current-user
scope; Android Keystore in the Android milestone).

### 6.4 Device enrollment and key establishment

1. **First device** creates the vault: generates the vault key, recovery key,
   and wraps the keyring. The recovery key is shown once with a confirmation step.
2. **Additional device** enrolls with the server (enrollment token from the
   admin CLI or issued by an existing device), then obtains the keyring by one of:
   - **Pairing**: it publishes a pairing request with its public keys; an
     existing device displays the request and a 6-digit short authentication
     string derived from both devices' public keys; the user confirms the same
     code on both screens; the existing device wraps the keyring for the new one.
   - **Recovery key** or **passphrase** entry.
3. **Revocation**: an existing device revokes another; the server rejects its
   requests immediately; a new key epoch is created and wrapped for remaining
   devices. New content is unreadable by the revoked device. Content it already
   downloaded cannot be recalled (documented).
4. **Rotation**: manual or after revocation. Old epochs remain readable; optional
   background re-encryption of old chunks.

### 6.5 Request authentication and server hardening

- TLS required (server-terminated with provided certificates or ACME, or behind a
  reverse proxy). The client refuses plain HTTP except `localhost` in developer mode.
- Every request is signed by the device Ed25519 key over method, path, query,
  SHA-256 of the body, timestamp and a random nonce. The server rejects requests
  outside ±5 minutes or with a nonce seen in that window (replay protection).
- Authorization on every handler: device active → account → vault ownership.
- Rate limits per device and per IP (token bucket); body size limits per endpoint
  (chunk ≤ 1.2 MiB, commit ≤ 4 MiB / 1 000 entries, page ≤ 1 000 changes).
- The server never handles client paths. Blob storage is keyed by validated hex
  ids under sharded directories; writes are temp + fsync + rename.
- Inputs (ids, hashes, sizes, counts) are validated; the server verifies uploaded
  chunk length limits and that `rev_id = SHA-256(blob)`; it does not trust client
  claims it can check.
- Logs are structured (`log/slog`), never contain tokens, keys, ciphertext or
  request bodies; ids are truncated.
- Dependencies are minimal and pinned (`go.sum`, `Cargo.lock`); CI runs
  `govulncheck` and `cargo audit`-equivalent checks where available.

### 6.6 Metadata visible to the server

Account and device ids, vault ids, per-file opaque keys, revision ids and
parent links, chunk ids, ciphertext sizes, timing and IP addresses. Not visible:
file names, folder structure, content, key material. Number of files and edit
frequency can be inferred.

### 6.7 Malicious-server protections

- Integrity: AEAD with associated data binding vault, file key and parent revision;
  chunk ids verified after decryption.
- Rollback: clients refuse a change feed or head older than their checkpoint and
  surface it as an error instead of syncing backwards.
- Withholding: detectable only as stalled sync; reported to the user.
- Signed membership (each device list change signed by an existing device) is a
  hardening milestone (M6).

## 7. Go server

```text
sync-server/
  cmd/inkcove-sync-server/   main: serve, admin, migrate, backup
  internal/config          env + file configuration, validation
  internal/store           SQLite (WAL) metadata, migrations, transactions
  internal/blobstore       content-addressed filesystem store
  internal/auth            request signatures, nonce cache, enrollment
  internal/api             HTTP handlers, limits, rate limiting
  internal/gc              retention, refcounts, garbage collection
  internal/metrics         Prometheus text exposition
  docs/                    design, protocol, security, deployment, recovery
  Dockerfile, compose.yaml
```

Storage: SQLite in WAL mode via a pure-Go driver (no cgo, simple cross-compile),
one writer goroutine for commits, blobs on the local filesystem. Every commit is a
single transaction: CAS checks, chunk existence and quota checks, revision
inserts, head updates, refcount increments, sequence assignment.

Retention: heads are kept forever; superseded revisions are kept for a
configurable period (default 90 days) for version history, then pruned.
Chunks reach zero references → deleted after a grace period (default 7 days) by
the GC job, so in-flight uploads are never collected.

Run `inkcove-sync-server backup` to create a database snapshot, then back up
the `blobs/` directory as described in the [deployment guide](DEPLOYMENT.md#backups).

Observability: `/healthz`, `/readyz`, `/metrics`; request ids; slow-query logging.

## 8. Rust client

```text
rust/crates/mochi-sync/      engine (no UI deps; vendorable by Android)
  crypto, keys, chunker, objects, state (SQLite), scanner, merge,
  protocol (HTTP client), engine (state machine), scheduler
rust/crates/mochi-app/       integration
  Cloud Sync page, settings, background worker, tree/tab indicators
```

The app owns one background worker thread per workspace; the UI only sends
commands (sync now, pause, update selection) and receives status snapshots
over channels. The worker never touches UI state and the UI never blocks on it.

UI: a Cloud Sync page with connection setup (server URL, enrollment token),
recovery key display and confirmation, device list (pair, revoke), a workspace
tree with tri-state checkboxes, exclusion patterns, maximum file size, interval,
pause/resume, sync now, status/progress/last success/pending count/errors, and a
conflict list with open/keep/restore actions. Tree and tab indicators show
synced, pending, syncing, failed and conflict states and can be turned off.

## 9. Protocol summary (v1)

All endpoints under `/v1`, JSON except chunk bodies (`application/octet-stream`).

| Endpoint | Purpose |
| --- | --- |
| `GET /v1/info` | protocol versions, limits, server time (no auth) |
| `POST /v1/enroll` | redeem enrollment token; register device keys |
| `POST /v1/vaults`, `GET /v1/vaults` | create / list vaults |
| `POST /v1/vaults/{v}/keyrings` · `GET …/keyrings/{slot}` | atomic generation-checked keyring writes; wrapped keyrings (device, recovery, passphrase) |
| `POST/GET /v1/vaults/{v}/pairings` · `POST …/pairings/{id}/{claim,approve,reject}` | pairing requests and approvals |
| `POST /v1/vaults/{v}/chunks/missing` | batched existence check |
| `PUT /v1/vaults/{v}/chunks/{id}` · `POST .../chunks/pack` | upload one / many small chunks |
| `GET /v1/vaults/{v}/chunks/{id}` | download |
| `POST /v1/vaults/{v}/commits` | atomic CAS commit; idempotent by `commit_id` |
| `GET /v1/vaults/{v}/changes?since=` | paged change feed |
| `GET /v1/vaults/{v}/files/{file_key}/revisions` | version history |
| `GET/DELETE /v1/devices/...` | list / revoke devices |

[PROTOCOL.md](PROTOCOL.md) is the normative wire specification (signing string,
error codes, pack format, limits).

Protocol versioning: clients send `Mochi-Sync-Protocol: 1`; the server advertises
supported versions in `/v1/info`. Object formats carry a version byte so new
clients can read old objects. Unknown fields in encrypted metadata are preserved.

## 10. Testing strategy

- Unit tests: crypto vectors, chunker stability, object encoding, merge table
  (every row in §5), path validation.
- Server tests: handlers, auth (signature, clock skew, nonce replay), CAS and
  idempotency, quotas, GC, migrations, crash during commit (transaction rollback),
  corrupted blob detection.
- Integration tests: the Rust engine against the real Go binary started per test,
  with a fault-injecting proxy (drops, delays, truncation, 5xx, connection reset).
- Multi-device simulation: N simulated devices with random operation streams,
  random interleavings, offline periods and reconnection order; invariants:
  convergence, no lost content (every written version is reachable as a file,
  conflict copy, or history entry), no plaintext on the server.
- Stress: 10 000 files, 1 GiB vault, large single files; recorded benchmarks for
  bytes transferred, request counts, CPU, memory and storage.
- Security tests: revoked device, replayed request, tampered blob, rolled-back
  feed, path traversal names, oversized requests.

## 11. Milestones and acceptance criteria

| # | Scope | Acceptance |
| --- | --- | --- |
| M0 | This design | Design decisions documented |
| M1 ✅ | `mochi-sync` core: crypto, keys, chunker, objects, path rules | Test vectors pass; chunk boundaries stable under insertions; tampering detected |
| M2 ✅ | Go server: store, blobstore, auth, API, limits, GC, Docker | Handler + concurrency tests pass; CAS and idempotency covered by tests; replay rejected |
| M3 ◐ | Engine: state DB, scanner, pull/reconcile/push, merge, conflicts | Integration + fault-injection + multi-device simulation pass (done: integration and randomized multi-device tests against the real server; pending: fault-injecting proxy tests, 3-way text merge — concurrent edits currently keep both versions) |
| M4 ◐ | Keys: vault creation, recovery key, passphrase, pairing, revocation, rotation | Lost-device and revoked-device scenarios pass end to end (done: creation, recovery key, passphrase, revocation; pending: pairing SAS, key rotation) |
| M5 ◐ | App: worker, Cloud Sync page, selection tree, settings, indicators | UI tests; editing never blocked with server down (done: Settings → Cloud sync, worker, selection tree, options; pending: tree/tab indicators) |
| M6 | Hardening: signed membership, stress/benchmarks, docs, CI, export allowlist | Benchmarks recorded; docs complete; CI green |
| M7 | Android integration (separate repository) | Engine vendored; WorkManager scheduling |

### 11.1 Implementation notes (2026-10-19)

- Client: `mochi-sync::{protocol, state, engine, account}`; app worker in
  `mochi-app/src/cloud_sync_runtime.rs`, page in Settings → Cloud sync.
- Each workspace has its own device registration and state in
  `.mochi/sync/` (`state.sqlite3`, `run.lock`, `trash/`). An exclusive run lock
  keeps two windows or processes from syncing one workspace at the same time.
- Replaced or remotely deleted local files go to `.mochi/sync/trash/` for 30 days.
- `.git` folders are never synchronized (in addition to `.mochi/`).
- The keyring is not cached on disk; every run unwraps it from the device slot.
- Tests: `cargo test -p mochi-sync` runs the engine against the real Go server
  (built with `go build`, or `INKCOVE_SYNC_SERVER_BIN`), including a randomized
  three-device simulation; `cargo test -p mochi-app cloud_sync` drives the
  Settings worker end to end.

## 12. Future work

Selective sync of `.mochi` data (agenda, templates) with format-specific merges;
S3-compatible blob backend; multi-user shared vaults; signed transparency log for
the change feed.
