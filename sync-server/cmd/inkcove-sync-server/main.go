// Command inkcove-sync-server is the self-hosted Inkcove cloud sync server.
//
//	inkcove-sync-server serve [flags]               run the HTTPS API
//	inkcove-sync-server migrate [flags]             apply database migrations and exit
//	inkcove-sync-server admin <command> [flags]     manage accounts and tokens
//	inkcove-sync-server backup --out <file> [flags] write a consistent database snapshot
//	inkcove-sync-server gc [flags]                  run one garbage collection pass
//	inkcove-sync-server fsck [--repair] [flags]     verify blobs and counters
//	inkcove-sync-server healthcheck [url]           exit 0 when /readyz answers 200
//	inkcove-sync-server version
package main

import (
	"context"
	"crypto/tls"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"log/slog"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"strconv"
	"sync"
	"syscall"
	"time"

	"mochi/sync-server/internal/api"
	"mochi/sync-server/internal/blobstore"
	"mochi/sync-server/internal/config"
	"mochi/sync-server/internal/gc"
	"mochi/sync-server/internal/lockfile"
	"mochi/sync-server/internal/metrics"
	"mochi/sync-server/internal/store"
)

func main() {
	if err := run(os.Args[1:]); err != nil {
		fmt.Fprintln(os.Stderr, "error:", err)
		os.Exit(1)
	}
}

const usage = `usage: inkcove-sync-server <serve|migrate|admin|backup|gc|fsck|healthcheck|version> [flags]
admin commands:
  create-account --name <name> [--quota-mib N] [--token-hours H]
  issue-token --account <id> [--token-hours H]
  list-accounts
  set-quota --account <id> --quota-mib N
  disable-account --account <id> | enable-account --account <id>
  list-devices --account <id>
  revoke-device --account <id> --device <id>`

func run(args []string) error {
	if len(args) == 0 {
		args = []string{"serve"}
	}
	command, rest := args[0], args[1:]
	switch command {
	case "version":
		fmt.Println("inkcove-sync-server", api.Version, "protocol", api.ProtocolVersion, "schema", store.SchemaVersion())
		return nil
	case "healthcheck":
		// For container health checks (the runtime image has no curl).
		target := "http://127.0.0.1:8080/readyz"
		if len(rest) > 0 {
			target = rest[0]
		}
		client := &http.Client{Timeout: 5 * time.Second}
		res, err := client.Get(target)
		if err != nil {
			return err
		}
		res.Body.Close()
		if res.StatusCode != http.StatusOK {
			return fmt.Errorf("not ready: %s", res.Status)
		}
		return nil
	case "serve", "migrate", "backup", "gc", "fsck":
	case "admin":
		if len(rest) == 0 {
			return errors.New(usage)
		}
		return admin(rest[0], rest[1:])
	case "-h", "--help", "help":
		fmt.Println(usage)
		return nil
	default:
		return errors.New(usage)
	}
	fs := flag.NewFlagSet(command, flag.ContinueOnError)
	finish := config.Register(fs)
	out := fs.String("out", "", "backup: destination file")
	repair := fs.Bool("repair", false, "fsck: delete orphan blobs and fix counters")
	if err := fs.Parse(rest); err != nil {
		return err
	}
	cfg, err := finish()
	if err != nil {
		return err
	}
	log := newLogger(cfg)
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer cancel()
	if command == "serve" || command == "gc" || command == "fsck" {
		// Blob locks are in-process, so blob mutations need a single process.
		if err := os.MkdirAll(cfg.DataDir, 0o700); err != nil {
			return err
		}
		lock, err := lockfile.Acquire(cfg.DataDir)
		if err != nil {
			return err
		}
		defer lock.Release()
	}
	st, blobs, err := open(ctx, cfg)
	if err != nil {
		return err
	}
	defer st.Close()
	reg := metrics.New()
	collector := &gc.Collector{Store: st, Blobs: blobs, Metrics: reg, Log: log,
		Retention: cfg.Retention, Grace: cfg.ChunkGrace}
	switch command {
	case "migrate":
		fmt.Println("database is at schema version", store.SchemaVersion())
		return nil
	case "backup":
		return backup(ctx, st, *out)
	case "gc":
		result, err := collector.Once(ctx)
		if err == nil {
			fmt.Printf("pruned %d revisions, deleted %d chunks\n", result.Revisions, result.Chunks)
		}
		return err
	case "fsck":
		report, orphans, err := collector.Fsck(ctx, *repair)
		if err != nil {
			return err
		}
		encoded, _ := json.MarshalIndent(map[string]any{"report": report, "orphan_blobs": len(orphans)}, "", "  ")
		fmt.Println(string(encoded))
		if len(report.MissingBlobs)+len(report.CorruptBlobs) > 0 {
			return errors.New("fsck found missing or corrupt blobs; restore them from a backup")
		}
		return nil
	}
	return serve(ctx, cfg, st, blobs, reg, collector, log)
}

func newLogger(cfg config.Config) *slog.Logger {
	var level slog.Level
	_ = level.UnmarshalText([]byte(cfg.LogLevel))
	opts := &slog.HandlerOptions{Level: level}
	if cfg.LogFormat == "text" {
		return slog.New(slog.NewTextHandler(os.Stderr, opts))
	}
	return slog.New(slog.NewJSONHandler(os.Stderr, opts))
}

func open(ctx context.Context, cfg config.Config) (*store.Store, *blobstore.Store, error) {
	if err := os.MkdirAll(cfg.DataDir, 0o700); err != nil {
		return nil, nil, err
	}
	st, err := store.Open(ctx, cfg.DatabasePath())
	if err != nil {
		return nil, nil, fmt.Errorf("open database: %w", err)
	}
	blobs, err := blobstore.Open(cfg.BlobDir())
	if err != nil {
		st.Close()
		return nil, nil, err
	}
	return st, blobs, nil
}

func backup(ctx context.Context, st *store.Store, out string) error {
	if out == "" {
		return errors.New("backup requires --out <file>")
	}
	if _, err := os.Stat(out); err == nil {
		return fmt.Errorf("%s already exists; refusing to overwrite", out)
	}
	if err := os.MkdirAll(filepath.Dir(out), 0o700); err != nil {
		return err
	}
	if err := st.Backup(ctx, out); err != nil {
		return err
	}
	fmt.Println("database snapshot written to", out)
	fmt.Println("copy the blobs directory after this snapshot; see docs/DEPLOYMENT.md")
	return nil
}

func serve(ctx context.Context, cfg config.Config, st *store.Store, blobs *blobstore.Store,
	reg *metrics.Registry, collector *gc.Collector, log *slog.Logger) error {
	if err := cfg.ServeError(); err != nil {
		return err
	}
	_ = blobs.CleanTemp()
	serveCtx, cancelServe := context.WithCancel(ctx)
	defer cancelServe()

	server := api.New(cfg, st, blobs, reg, log)
	httpServer := &http.Server{
		Addr:              cfg.Listen,
		Handler:           server,
		ReadHeaderTimeout: 10 * time.Second,
		ReadTimeout:       60 * time.Second,
		WriteTimeout:      5 * time.Minute,
		IdleTimeout:       2 * time.Minute,
		MaxHeaderBytes:    32 << 10,
		TLSConfig:         &tls.Config{MinVersion: tls.VersionTLS12},
	}
	var wg sync.WaitGroup
	wg.Add(1)
	go func() {
		defer wg.Done()
		collector.Run(serveCtx, cfg.GCInterval)
	}()
	var metricsServer *http.Server
	if cfg.MetricsListen != "" {
		mux := http.NewServeMux()
		mux.Handle("GET /metrics", reg.Handler())
		metricsServer = &http.Server{
			Addr:              cfg.MetricsListen,
			Handler:           mux,
			ReadHeaderTimeout: 10 * time.Second,
			ReadTimeout:       15 * time.Second,
			WriteTimeout:      15 * time.Second,
			IdleTimeout:       time.Minute,
		}
		wg.Add(1)
		go func() {
			defer wg.Done()
			if err := metricsServer.ListenAndServe(); err != nil && !errors.Is(err, http.ErrServerClosed) {
				log.Error("metrics listener failed", "err", err)
			}
		}()
	}
	errs := make(chan error, 1)
	go func() {
		log.Info("listening", "addr", cfg.Listen, "tls", cfg.TLSCert != "", "version", api.Version)
		if cfg.TLSCert != "" {
			errs <- httpServer.ListenAndServeTLS(cfg.TLSCert, cfg.TLSKey)
		} else {
			errs <- httpServer.ListenAndServe()
		}
	}()
	var serveErr error
	shutdownHTTP := false
	select {
	case serveErr = <-errs:
	case <-serveCtx.Done():
		shutdownHTTP = true
	}
	cancelServe()
	log.Info("shutting down")
	shutdown, cancelShutdown := context.WithTimeout(context.Background(), cfg.ShutdownGrace)
	defer cancelShutdown()
	if metricsServer != nil {
		_ = metricsServer.Shutdown(shutdown)
	}
	if shutdownHTTP {
		serveErr = httpServer.Shutdown(shutdown)
	}
	wg.Wait()
	return serveErr
}

func admin(command string, args []string) error {
	fs := flag.NewFlagSet("admin "+command, flag.ContinueOnError)
	finish := config.Register(fs)
	name := fs.String("name", "", "account name")
	account := fs.String("account", "", "account id")
	device := fs.String("device", "", "device id")
	quotaMiB := fs.Int64("quota-mib", -1, "quota in MiB (0: unlimited)")
	tokenHours := fs.Int("token-hours", 24, "enrollment token lifetime in hours (max 168)")
	if err := fs.Parse(args); err != nil {
		return err
	}
	cfg, err := finish()
	if err != nil {
		return err
	}
	ctx := context.Background()
	st, _, err := open(ctx, cfg)
	if err != nil {
		return err
	}
	defer st.Close()
	ttl := time.Duration(min(max(*tokenHours, 1), 168)) * time.Hour
	switch command {
	case "create-account":
		if *name == "" {
			return errors.New("--name is required")
		}
		quota := cfg.DefaultQuota
		if *quotaMiB >= 0 {
			quota = *quotaMiB << 20
		}
		acct, err := st.CreateAccount(ctx, *name, quota)
		if err != nil {
			return err
		}
		token, err := st.IssueToken(ctx, acct.ID, "admin", ttl)
		if err != nil {
			return err
		}
		fmt.Println("account:", acct.ID)
		fmt.Println("enrollment token (single use, expires in", ttl, "):", token)
	case "issue-token":
		token, err := st.IssueToken(ctx, *account, "admin", ttl)
		if err != nil {
			return err
		}
		fmt.Println("enrollment token (single use, expires in", ttl, "):", token)
	case "list-accounts":
		accounts, err := st.Accounts(ctx)
		if err != nil {
			return err
		}
		for _, a := range accounts {
			state := "active"
			if a.Disabled {
				state = "disabled"
			}
			quota := "unlimited"
			if a.QuotaBytes > 0 {
				quota = strconv.FormatInt(a.QuotaBytes>>20, 10) + " MiB"
			}
			fmt.Printf("%s  %-20s  used %d MiB  quota %s  %s\n", a.ID, a.Name, a.UsedBytes>>20, quota, state)
		}
	case "set-quota":
		if *quotaMiB < 0 {
			return errors.New("--quota-mib is required")
		}
		return st.SetAccountQuota(ctx, *account, *quotaMiB<<20)
	case "disable-account", "enable-account":
		return st.SetAccountDisabled(ctx, *account, command == "disable-account")
	case "list-devices":
		devices, err := st.Devices(ctx, *account)
		if err != nil {
			return err
		}
		for _, d := range devices {
			state := "active"
			if d.Revoked {
				state = "revoked"
			}
			fmt.Printf("%s  %-24s  last seen %s  %s\n", d.ID, d.Name,
				time.Unix(d.LastSeen, 0).UTC().Format(time.RFC3339), state)
		}
	case "revoke-device":
		return st.RevokeDevice(ctx, *account, *device, "admin")
	default:
		return errors.New(usage)
	}
	return nil
}
