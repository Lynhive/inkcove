# inkcove-sync-server

A self-hosted, end-to-end encrypted sync server for Inkcove workspaces.

- **Zero knowledge.** Clients encrypt file content, names and folder structure
  before upload. The server stores opaque chunks and revisions, and verifies only
  what it can without keys.
- **Atomic commits.** Each file has a linear history with atomic
  compare-and-swap commits. Commits are idempotent and the change feed is
  gap-free, so the server never picks a winner silently. Conflicts go back to the
  client, which keeps both versions.
- **Chunked transfers.** Content-defined chunks are deduplicated per vault, small chunks
  are packed, and transfers resume at chunk granularity.
- **Single-binary deployment.** One static Go binary with SQLite and a blob directory. It
  includes Docker/Caddy deployment, backups, `fsck`, Prometheus metrics and
  structured logs.

```sh
go test ./...
go build -o inkcove-sync-server ./cmd/inkcove-sync-server
./inkcove-sync-server admin create-account --data ./data --name me   # prints an enrollment token
./inkcove-sync-server serve --data ./data --listen 127.0.0.1:8080 --allow-plain-http
```

Documentation:

- [DESIGN.md](docs/DESIGN.md): architecture, threat model, conflict rules, milestones
- [PROTOCOL.md](docs/PROTOCOL.md): wire protocol v1
- [DEPLOYMENT.md](docs/DEPLOYMENT.md): VPS/Docker setup, configuration, backups, monitoring

Requires Go 1.27.4 or newer. The minimum patched toolchain is set in `go.mod` and used by CI; Docker builds use Go 1.27.4. No cgo is needed.
