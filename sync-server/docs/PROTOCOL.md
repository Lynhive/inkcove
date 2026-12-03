# Inkcove Sync Protocol v1

This is the wire contract between Inkcove clients and `inkcove-sync-server`. The
design rationale is in [DESIGN.md](DESIGN.md); this file is normative for
implementations.

## Conventions

- Base URL: `https://<host>`. Every endpoint lives under `/v1` except health checks.
- Bodies are JSON (`application/json`) unless marked binary (`application/octet-stream`).
- Ids are lowercase hex. **Short ids** have 32 characters (16 bytes): account,
  device, vault, commit, pairing. **Long ids** have 64 characters (32 bytes):
  chunk, revision, file key, token, public keys.
- Binary fields inside JSON (`blob`) are standard padded base64.
- Times are Unix seconds.
- Clients send `Mochi-Sync-Protocol: 1`; any other value is rejected with `400 unsupported_protocol`.

The `Mochi-*` signing headers and canonical request prefix are protocol v1
identifiers retained for compatibility. Responses include `Inkcove-Request-Id`
and the compatibility alias `Mochi-Request-Id`, with the same request id.

## Errors

```json
{"error": {"code": "conflict", "message": "…", "request_id": "…"}, "conflicts": [...]}
```

| Status | `code` | Meaning / extra fields |
| --- | --- | --- |
| 400 | `bad_request`, `bad_json`, `bad_id`, `unsupported_protocol` | Malformed input |
| 401 | `unauthorized` | Unknown device or bad signature |
| 401 | `clock_skew` | Timestamp outside ±5 min; `server_time` gives the server clock |
| 401 | `replay` | Nonce reused |
| 401 | `invalid_token` | Enrollment token unknown, expired, disabled, or already used by another key pair |
| 403 | `revoked` | Device revoked or account disabled |
| 404 | `not_found` | Also returned for resources of other accounts |
| 409 | `conflict` | Commit CAS failed; `conflicts: [{file_key, head}]` (`head` is `""` if the file has no head) |
| 409 | `exists` | Duplicate vault id, signing key, or revision id |
| 409 | `commit_id_reused` | Same `commit_id` with a different body |
| 409 | `generation_mismatch` | Keyring CAS failed; `current: {slot: generation}` |
| 409 | `checkpoint_ahead` | `since` is beyond the server's sequence; possible server rollback, so do **not** sync |
| 413 | `too_large` | Body exceeds the endpoint limit |
| 422 | `missing_chunks` | `missing: [chunk ids]` must be uploaded before the commit |
| 422 | `invalid`, `too_many` | Semantically invalid (e.g. keyring for a revoked device) |
| 429 | `rate_limited`, `too_many` | Honour `Retry-After` |
| 500 | `corrupt_blob` | Stored data failed its integrity check (operator action needed) |
| 503 | `busy` | Replay cache full; retry with backoff |
| 507 | `quota_exceeded` | Account quota reached |

Clients must retry `429`, `503`, `5xx` and network errors with exponential
backoff and jitter. Every mutating request is idempotent or CAS-guarded, so
retries are always safe.

## Request signing

Every endpoint except `/healthz`, `/readyz` and `/v1/info` is signed with the
device's Ed25519 key:

| Header | Value |
| --- | --- |
| `Mochi-Device` | device id, or `enroll` for `POST /v1/enroll` |
| `Mochi-Timestamp` | Unix seconds (client clock corrected by the `server_time` offset) |
| `Mochi-Nonce` | 32 random hex characters, new for every request |
| `Mochi-Signature` | 128 hex characters: Ed25519 signature over the canonical request |

Canonical request (UTF-8, `\n` separated, no trailing newline):

```text
mochi-sync request v1
<METHOD>
<escaped path exactly as sent, e.g. /v1/vaults/abc/changes>
<raw query exactly as sent, without "?" (empty line if none)>
<lowercase hex SHA-256 of the body bytes (SHA-256 of empty input if no body)>
<timestamp>
<nonce>
<Mochi-Device value>
```

The server rejects timestamps more than 5 minutes from its clock, timestamps
before the server process started (so a nonce cache lost to a restart cannot
be exploited), and nonces seen within the window. On `clock_skew`, the client
stores `server_time - local_time` as its offset and retries once.

## Endpoints

### Unauthenticated

`GET /v1/info` returns `{name, version, protocols: [1], server_time, limits}`.
`limits` holds `max_chunk_bytes`, `max_pack_bytes`, `max_commit_bytes`,
`max_commit_entries`, `max_revision_bytes`, `max_chunk_refs`, `max_batch_ids`,
`max_page_changes` and `max_keyring_bytes`. Clients must respect these limits.

`GET /healthz` reports that the process is alive. `GET /readyz` reports that the database is reachable.

### Enrollment and devices

`POST /v1/enroll` (`Mochi-Device: enroll`, signed with the key being registered)

```json
{"token": "<64 hex>", "name": "Laptop", "signing_key": "<ed25519 pub hex>", "agreement_key": "<x25519 pub hex>"}
```

It returns `201 {"device_id", "account_id"}`. A token registers one device. If the
response is lost, retry with the same token, signing key and agreement key, a
fresh nonce and signature. Until the token's original expiry (inclusive), the
server returns the same `201` and ids without creating or updating a device;
the original device name is retained. A different key pair, revoked device or
disabled account returns `401 invalid_token`, as does any retry after expiry.
Retries do not extend expiry. A failed signature does not consume the token.

- `GET /v1/devices` returns `{devices: [{id, name, signing_key, agreement_key, created, last_seen, revoked}], self}`.
- `DELETE /v1/devices/{id}` revokes the device and returns `204`. It takes effect
  immediately and deletes the device's wrapped keyrings. A device may revoke
  itself, which signs it out.
- `POST /v1/devices/tokens` takes `{"ttl_seconds": 3600}` (the server caps it at
  7 days) and returns `201 {token, expires}`. The token enrolls another device
  into the same account.

### Vaults and keyrings

- `POST /v1/vaults` takes `{"vault_id": "<short id generated by the client>"}` and returns `201 {id, created, seq}`.
- `GET /v1/vaults` returns `{vaults: [...]}`.
- `GET /v1/vaults/{v}/keyrings` returns `{slots: [{slot, generation, updated, updated_by}]}`, without blobs.
- `GET /v1/vaults/{v}/keyrings/{slot}` returns `{slot, blob, generation, updated, updated_by}`.
  A `device:<id>` slot is readable only by that device.
- `POST /v1/vaults/{v}/keyrings` applies 1–80 writes atomically:

```json
{"writes": [{"slot": "device:<id>|recovery|passphrase", "blob": "<base64>|null", "expected": 3}]}
```

Each write succeeds only if the slot's current generation equals `expected`
(use `0` for a slot that doesn't exist yet). A `null` blob deletes the slot. The
response is `{generations: {slot: new}}`. Device slots must name active devices
of the account. Rotation writes every slot in one request.

### Pairing (adding a device without the recovery key)

1. The new device sends `POST /v1/vaults/{v}/pairings` and gets back `201 {id, state: "pending", device, expires}`. The request expires after 10 minutes.
2. An existing device lists requests with `GET /v1/vaults/{v}/pairings` and calls `POST …/pairings/{id}/claim`, which sets the state to `claimed`.
3. Both devices read `GET …/pairings/{id}` and get both devices' public keys.
   Each one displays a 6-digit code derived from the two key sets (DESIGN §6.4),
   and the user confirms that the codes match.
4. The existing device writes `device:<new id>` through the keyrings endpoint, then calls `POST …/pairings/{id}/approve`.
5. The new device sees `approved` and reads its keyring slot.

`POST …/pairings/{id}/reject` cancels a request. At most 5 requests may be open per vault.

### Chunks

Chunks are encrypted client-side. A vault stores each chunk id once, and the first upload wins.

- `POST /v1/vaults/{v}/chunks/missing` takes `{"ids": [...]}` (up to `max_batch_ids`)
  and returns `{missing: [...]}`. It also restarts the GC grace period of any
  unreferenced chunk it reports as present.
- `PUT /v1/vaults/{v}/chunks/{id}` takes the chunk as a binary body and returns
  `201 {created: true}`, or `200 {created: false}` if the chunk already existed.
- `POST /v1/vaults/{v}/chunks/pack` takes a binary pack and returns `{stored, existing}`.
- `GET /v1/vaults/{v}/chunks/{id}` returns the chunk as a binary body.
- `POST /v1/vaults/{v}/chunks/fetch` takes `{"ids": [...]}` and returns a binary pack.
  For an id the vault does not have, the record has length `0xFFFFFFFF` and no data.
  The response stops before it would exceed `max_pack_bytes`. Request any ids
  that weren't returned again.

Pack format: a sequence of records, each `id (32 raw bytes) || length (u32 big-endian) || data`.
An uploaded pack holds at most `max_batch_ids` records and at most `max_pack_bytes` bytes.

### Commits

`POST /v1/vaults/{v}/commits`

```json
{
  "commit_id": "<short id, random per logical commit, reused on retry>",
  "entries": [{
    "file_key": "<long id>",
    "parent_rev": "<long id of the head this edit is based on, or \"\" to create>",
    "rev_id": "<hex SHA-256 of blob>",
    "chunk_refs": ["<chunk id>", ...],
    "blob": "<base64 encrypted revision>"
  }]
}
```

- **Atomic.** Either every entry is applied or none are.
- **Compare-and-swap.** Every `parent_rev` must equal the file's current head;
  otherwise the server returns `409 conflict` listing each conflicting file and
  its current head.
- **Validation.** The server checks `rev_id = SHA-256(blob)`, that file keys are
  unique, the size limits, and that every chunk exists (otherwise
  `422 missing_chunks`).
- **Idempotent.** Resending the identical body with the same `commit_id` returns
  the original `{seq, replayed: true}`.

On success it returns `{seq, replayed: false}`. `seq` is the vault's gap-free
commit sequence number.

### Change feed and history

`GET /v1/vaults/{v}/changes?since=<checkpoint>&limit=<n>` returns:

```json
{"changes": [{"seq", "file_key", "rev_id", "parent_rev", "chunk_refs", "blob", "device_id", "created"}],
 "next": 42, "more": false}
```

Changes come in commit order. A page never splits a commit. Store `next` as the
checkpoint only after applying the page, and repeat while `more` is true.
Revisions removed by retention are left out of the feed, because a newer
revision of the same file always follows later in it. If `since` is greater
than the server's sequence, the server returns `409 checkpoint_ahead`.

`GET /v1/vaults/{v}/files/{file_key}/revisions?before=<seq>&limit=<n≤200>`
returns `{revisions: [...]}`, newest first. Retained history is 90 days by default.

## Limits (defaults)

| Limit | Default |
| --- | --- |
| Chunk | 1 MiB |
| Pack | 8 MiB |
| Commit body | 16 MiB; 1 000 entries; revision blob ≤ 4 MiB; ≤ 65 536 chunk refs |
| Batch ids | 1 000 |
| Feed page | 1 000 revisions (rounded up to the end of a commit) |
| Keyring blob | 64 KiB |
| Rate | 50 req/s per device (burst 400); 1 req/s per IP for unauthenticated and failed requests (burst 20) |
