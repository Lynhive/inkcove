# Deploying inkcove-sync-server

The server is one static binary with a data directory:

- `mochi-sync.db` is the SQLite (WAL) metadata database.
- `blobs/` holds the encrypted chunks.

The database filename is retained for compatibility with existing data directories.

Clients encrypt note contents, file names and folder structure before upload. The server stores ciphertext and wrapped keyrings alongside account, device and sync metadata; see [metadata visible to the server](DESIGN.md#66-metadata-visible-to-the-server).

## Requirements

- Linux, macOS or Windows. Any VPS with 512 MB RAM is enough for personal use.
- A domain name with TLS: either Caddy/nginx in front, or a certificate file.
- Disk space for your notes plus about 30% for version history (90 days by default).

## Option A: Docker Compose with automatic TLS (recommended)

```sh
git clone <repository> && cd sync-server
SYNC_DOMAIN=sync.example.com docker compose up -d
docker compose exec sync inkcove-sync-server admin create-account --name me
```

The last command prints an **enrollment token**. In Inkcove, open
**Settings → Cloud sync**, enter `https://sync.example.com` and the token, and
the device enrolls. Then create the vault and store the 24-word recovery key it
shows. Each token registers one device. If registration loses its response,
retry on the same device with the same token before it expires. To add another device, generate a token under
**Devices** on a connected device (or run `admin issue-token --account <id>`),
connect with it on the new device, and enter the recovery key or passphrase.

Caddy obtains and renews certificates automatically. The sync container is
read-only, runs as a non-root user, and is reachable only through Caddy. Metrics
are served on `:9090` inside the compose network.

## Option B: binary behind your own proxy, or with direct TLS

```sh
CGO_ENABLED=0 go build -trimpath -o inkcove-sync-server ./cmd/inkcove-sync-server
./inkcove-sync-server admin create-account --data /var/lib/inkcove-sync --name me
# Direct TLS:
./inkcove-sync-server serve --data /var/lib/inkcove-sync --listen :443 \
    --tls-cert /etc/ssl/sync.pem --tls-key /etc/ssl/sync.key
# Or behind a TLS-terminating proxy on the same host:
./inkcove-sync-server serve --data /var/lib/inkcove-sync --listen 127.0.0.1:8080 \
    --allow-plain-http --trusted-proxies 127.0.0.1/32
```

The server refuses to start without TLS unless you pass `--allow-plain-http`.
Clients refuse `http://` URLs except `localhost` in developer mode.

A minimal `/etc/systemd/system/inkcove-sync.service` unit:

```ini
[Service]
ExecStart=/usr/local/bin/inkcove-sync-server serve --data /var/lib/inkcove-sync --listen 127.0.0.1:8080 --allow-plain-http --trusted-proxies 127.0.0.1/32
User=inkcove-sync
StateDirectory=inkcove-sync
NoNewPrivileges=true
ProtectSystem=strict
ReadWritePaths=/var/lib/inkcove-sync
Restart=on-failure
```

## Configuration

Server configuration flags have `INKCOVE_SYNC_*` environment variables, for example
`--retention-days` becomes `INKCOVE_SYNC_RETENTION_DAYS`. Existing `MOCHI_SYNC_*`
variables are also accepted. Flags take precedence, followed by `INKCOVE_SYNC_*`,
then `MOCHI_SYNC_*`.

For an existing installation, keep its current `--data` directory. The paths and
service account above are examples for a new installation.

| Flag | Default | Purpose |
| --- | --- | --- |
| `--data` | `./data` | Data directory |
| `--listen` | `:8443` | API address |
| `--tls-cert`, `--tls-key` | | Serve HTTPS directly |
| `--allow-plain-http` | false | Behind a TLS proxy only |
| `--trusted-proxies` | | CIDRs whose `X-Forwarded-For` header is believed (for rate limits) |
| `--metrics-listen` | off | Separate address for `/metrics` (Prometheus) |
| `--retention-days` | 90 | How long superseded versions are kept |
| `--chunk-grace-hours` | 168 | Delay before unreferenced chunks are deleted |
| `--gc-interval-minutes` | 60 | How often GC runs |
| `--default-quota-mib` | 0 | Quota for new accounts (0 means unlimited) |
| `--device-rate`, `--device-burst` | 50, 400 | Per-device rate limit |
| `--anon-rate`, `--anon-burst` | 1, 20 | Per-IP limit for unauthenticated and failed requests |
| `--log-format`, `--log-level` | json, info | Structured logs on stderr. Logs never contain tokens, keys or content |

## Administration

```sh
inkcove-sync-server admin create-account --name NAME [--quota-mib N]
inkcove-sync-server admin issue-token --account ID [--token-hours H]
inkcove-sync-server admin list-accounts
inkcove-sync-server admin set-quota --account ID --quota-mib N
inkcove-sync-server admin disable-account --account ID     # blocks all its devices
inkcove-sync-server admin list-devices --account ID
inkcove-sync-server admin revoke-device --account ID --device ID
```

Pass the same `--data` directory (or `INKCOVE_SYNC_DATA`) that the server uses.
Admin commands are safe to run while the server is running.

## Backups

The blobs directory is append-mostly. Back up the database first, then the
blobs, so that every chunk the snapshot references is in the blob copy:

```sh
inkcove-sync-server backup --data /var/lib/inkcove-sync --out /backup/inkcove-$(date +%F).db
rsync -a /var/lib/inkcove-sync/blobs/ /backup/blobs/
```

`backup` uses `VACUUM INTO`, so it is consistent and safe to run while the
server is serving. Chunks are deleted only after the grace period (7 days by
default), so a blob copy taken soon after the snapshot always covers it.

**Restore:**

1. Stop the server.
2. Put the snapshot at `<data>/mochi-sync.db` and remove any `-wal`/`-shm` files.
3. Restore `blobs/`.
4. Run `inkcove-sync-server fsck --data <data>`.
5. Start the server.

Clients that synced after the snapshot detect the rollback (`checkpoint_ahead`).
They stop and report it instead of syncing backwards. The user then chooses to
re-upload from that device; local data is never deleted.

## Maintenance

- `inkcove-sync-server fsck --data DIR` checks that every chunk record has an
  intact blob, finds orphan blobs, and checks reference counts and usage.
  `--repair` removes orphans older than the grace period and fixes the counters.
  Missing or corrupt blobs can only be restored from a backup; `fsck` exits
  non-zero when it finds any.
- `inkcove-sync-server gc` runs one GC pass by hand. The server also runs it every hour.
- `serve`, `gc` and `fsck` take an exclusive lock on the data directory, so only
  one of them can run at a time. Stop the server before running `gc` or
  `fsck --repair` by hand.
- `inkcove-sync-server migrate` applies schema migrations, which `serve` also does
  on start. A server refuses to open a database written by a newer version.

## Monitoring

- `/healthz` reports liveness and `/readyz` reports that the database is reachable.
  `inkcove-sync-server healthcheck` probes `/readyz` for container health checks.
- `/metrics` is served on `--metrics-listen` and covers:
  - request counts and latency by route
  - commits, revisions and CAS conflicts
  - chunk bytes in and out
  - GC activity
  - `mochi_sync_corrupt_blobs_total`, which should always be 0; alert on it
- Requests slower than 2 s are logged at `warn`, and every 5xx response is logged at `error` with its request id.
