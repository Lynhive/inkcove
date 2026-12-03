// Package config loads server settings from flags and INKCOVE_SYNC_* variables.
// MOCHI_SYNC_* variables remain supported for existing deployments.
// Flags win over environment variables; both are validated before start.
package config

import (
	"errors"
	"flag"
	"fmt"
	"net/netip"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

type Config struct {
	DataDir        string
	Listen         string
	TLSCert        string
	TLSKey         string
	AllowPlainHTTP bool
	TrustedProxies []netip.Prefix
	MetricsListen  string
	LogFormat      string
	LogLevel       string

	Retention     time.Duration
	ChunkGrace    time.Duration
	GCInterval    time.Duration
	MaxTokenTTL   time.Duration
	PairingTTL    time.Duration
	DefaultQuota     int64
	MaxNonces        int
	MaxHeavyInFlight int
	DeviceRate       float64
	DeviceBurst   int
	AnonRate      float64
	AnonBurst     int
	Limits        Limits
	ShutdownGrace time.Duration
}

// Limits bound every request the server accepts.
type Limits struct {
	MaxChunkBytes    int64 `json:"max_chunk_bytes"`
	MaxPackBytes     int64 `json:"max_pack_bytes"`
	MaxCommitBytes   int64 `json:"max_commit_bytes"`
	MaxCommitEntries int   `json:"max_commit_entries"`
	MaxRevisionBytes int64 `json:"max_revision_bytes"`
	MaxChunkRefs     int   `json:"max_chunk_refs"`
	MaxBatchIDs      int   `json:"max_batch_ids"`
	MaxPageChanges   int   `json:"max_page_changes"`
	MaxKeyringBytes  int64 `json:"max_keyring_bytes"`
}

func DefaultLimits() Limits {
	return Limits{
		MaxChunkBytes:    1 << 20,
		MaxPackBytes:     8 << 20,
		MaxCommitBytes:   16 << 20,
		MaxCommitEntries: 1000,
		MaxRevisionBytes: 4 << 20,
		MaxChunkRefs:     65536,
		MaxBatchIDs:      1000,
		MaxPageChanges:   1000,
		MaxKeyringBytes:  64 << 10,
	}
}

func (c Config) DatabasePath() string { return filepath.Join(c.DataDir, "mochi-sync.db") }
func (c Config) BlobDir() string      { return filepath.Join(c.DataDir, "blobs") }

func env(name, fallback string) string {
	if v, ok := os.LookupEnv("INKCOVE_SYNC_" + name); ok {
		return v
	}
	if v, ok := os.LookupEnv("MOCHI_SYNC_" + name); ok {
		return v
	}
	return fallback
}

// Register binds flags (with environment fallbacks) and returns a function
// that finalizes and validates the configuration after flag parsing.
func Register(fs *flag.FlagSet) func() (Config, error) {
	c := Config{Limits: DefaultLimits()}
	fs.StringVar(&c.DataDir, "data", env("DATA", "./data"), "data directory (database and blobs)")
	fs.StringVar(&c.Listen, "listen", env("LISTEN", ":8443"), "listen address")
	fs.StringVar(&c.TLSCert, "tls-cert", env("TLS_CERT", ""), "TLS certificate file (PEM)")
	fs.StringVar(&c.TLSKey, "tls-key", env("TLS_KEY", ""), "TLS private key file (PEM)")
	plain := fs.Bool("allow-plain-http", env("ALLOW_PLAIN_HTTP", "") == "true",
		"serve plain HTTP (only behind a TLS-terminating reverse proxy)")
	proxies := fs.String("trusted-proxies", env("TRUSTED_PROXIES", ""),
		"comma-separated CIDRs whose X-Forwarded-For is trusted")
	fs.StringVar(&c.MetricsListen, "metrics-listen", env("METRICS_LISTEN", ""),
		"separate address for /metrics (empty: disabled)")
	fs.StringVar(&c.LogFormat, "log-format", env("LOG_FORMAT", "json"), "json or text")
	fs.StringVar(&c.LogLevel, "log-level", env("LOG_LEVEL", "info"), "debug, info, warn or error")
	retention := fs.Int("retention-days", envInt("RETENTION_DAYS", 90), "days to keep superseded revisions")
	grace := fs.Int("chunk-grace-hours", envInt("CHUNK_GRACE_HOURS", 168), "hours before unreferenced chunks are deleted")
	gcEvery := fs.Int("gc-interval-minutes", envInt("GC_INTERVAL_MINUTES", 60), "minutes between GC runs")
	quota := fs.Int64("default-quota-mib", int64(envInt("DEFAULT_QUOTA_MIB", 0)), "quota for new accounts in MiB (0: unlimited)")
	fs.IntVar(&c.MaxNonces, "max-nonces", envInt("MAX_NONCES", 1_000_000), "replay cache capacity")
	fs.IntVar(&c.MaxHeavyInFlight, "max-heavy-inflight", envInt("MAX_HEAVY_INFLIGHT", 8), "concurrent heavy request limit")
	fs.Float64Var(&c.DeviceRate, "device-rate", envFloat("DEVICE_RATE", 50), "requests per second per device")
	fs.IntVar(&c.DeviceBurst, "device-burst", envInt("DEVICE_BURST", 400), "request burst per device")
	fs.Float64Var(&c.AnonRate, "anon-rate", envFloat("ANON_RATE", 1), "unauthenticated requests per second per IP")
	fs.IntVar(&c.AnonBurst, "anon-burst", envInt("ANON_BURST", 20), "unauthenticated burst per IP")
	return func() (Config, error) {
		c.AllowPlainHTTP = *plain
		c.Retention = time.Duration(*retention) * 24 * time.Hour
		c.ChunkGrace = time.Duration(*grace) * time.Hour
		c.GCInterval = time.Duration(*gcEvery) * time.Minute
		c.DefaultQuota = *quota << 20
		c.MaxTokenTTL = 7 * 24 * time.Hour
		c.PairingTTL = 10 * time.Minute
		c.ShutdownGrace = 20 * time.Second
		if c.MaxHeavyInFlight < 1 {
			return c, errors.New("max-heavy-inflight must be at least 1")
		}
		for _, part := range strings.Split(*proxies, ",") {
			if part = strings.TrimSpace(part); part == "" {
				continue
			}
			prefix, err := netip.ParsePrefix(part)
			if err != nil {
				return c, fmt.Errorf("trusted-proxies: %w", err)
			}
			c.TrustedProxies = append(c.TrustedProxies, prefix)
		}
		return c, c.Validate()
	}
}

func (c Config) Validate() error {
	var errs []error
	if c.DataDir == "" {
		errs = append(errs, errors.New("data directory is required"))
	}
	if (c.TLSCert == "") != (c.TLSKey == "") {
		errs = append(errs, errors.New("tls-cert and tls-key must be given together"))
	}
	if c.Retention < 24*time.Hour {
		errs = append(errs, errors.New("retention must be at least one day"))
	}
	if c.ChunkGrace < time.Hour {
		errs = append(errs, errors.New("chunk grace period must be at least one hour"))
	}
	if c.GCInterval < time.Minute {
		errs = append(errs, errors.New("gc interval must be at least one minute"))
	}
	if c.DefaultQuota < 0 || c.MaxNonces < 1000 || c.DeviceRate <= 0 || c.DeviceBurst < 1 || c.AnonRate <= 0 || c.AnonBurst < 1 {
		errs = append(errs, errors.New("quota, replay cache and rate limits must be positive"))
	}
	if c.MaxHeavyInFlight < 0 {
		errs = append(errs, errors.New("max-heavy-inflight must be positive"))
	}
	if c.LogFormat != "json" && c.LogFormat != "text" {
		errs = append(errs, errors.New("log-format must be json or text"))
	}
	return errors.Join(errs...)
}

// ServeError explains why the server refuses to start without TLS.
func (c Config) ServeError() error {
	if c.TLSCert == "" && !c.AllowPlainHTTP {
		return errors.New("TLS is required: set --tls-cert/--tls-key, or --allow-plain-http when a reverse proxy terminates TLS")
	}
	return nil
}

func envInt(name string, fallback int) int {
	if v, err := strconv.Atoi(env(name, "")); err == nil {
		return v
	}
	return fallback
}

func envFloat(name string, fallback float64) float64 {
	if v, err := strconv.ParseFloat(env(name, ""), 64); err == nil {
		return v
	}
	return fallback
}
