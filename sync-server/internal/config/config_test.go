package config

import (
	"flag"
	"os"
	"testing"
	"time"
)

func TestEnvironmentPrecedence(t *testing.T) {
	tests := []struct {
		name    string
		current *string
		legacy  *string
		want    string
	}{
		{name: "default", want: "default"},
		{name: "legacy", legacy: strptr("legacy"), want: "legacy"},
		{name: "current", current: strptr("current"), want: "current"},
		{name: "current wins", current: strptr("current"), legacy: strptr("legacy"), want: "current"},
		{name: "explicit empty wins", current: strptr(""), legacy: strptr("legacy"), want: ""},
	}
	for _, tt := range tests {
		t.Run(tt.name, func(t *testing.T) {
			for key, value := range map[string]*string{
				"INKCOVE_SYNC_DATA": tt.current,
				"MOCHI_SYNC_DATA":   tt.legacy,
			} {
				if value != nil {
					t.Setenv(key, *value)
					continue
				}
				// Setenv first records any inherited value for cleanup.
				t.Setenv(key, "")
				if err := os.Unsetenv(key); err != nil {
					t.Fatal(err)
				}
			}
			if got := env("DATA", "default"); got != tt.want {
				t.Fatalf("env(DATA) = %q, want %q", got, tt.want)
			}
		})
	}
}

func TestFlagsOverrideCurrentAndLegacyEnvironment(t *testing.T) {
	t.Setenv("INKCOVE_SYNC_DATA", "current")
	t.Setenv("MOCHI_SYNC_DATA", "legacy")
	t.Setenv("INKCOVE_SYNC_RETENTION_DAYS", "30")
	t.Setenv("MOCHI_SYNC_RETENTION_DAYS", "60")
	t.Setenv("INKCOVE_SYNC_DEVICE_RATE", "25.5")
	t.Setenv("MOCHI_SYNC_DEVICE_RATE", "10")
	t.Setenv("INKCOVE_SYNC_ALLOW_PLAIN_HTTP", "true")
	t.Setenv("MOCHI_SYNC_ALLOW_PLAIN_HTTP", "false")
	fs := flag.NewFlagSet("test", flag.ContinueOnError)
	finish := Register(fs)
	if err := fs.Parse([]string{"--data", "flag"}); err != nil {
		t.Fatal(err)
	}
	cfg, err := finish()
	if err != nil {
		t.Fatal(err)
	}
	if cfg.DataDir != "flag" || cfg.Retention != 30*24*time.Hour || cfg.DeviceRate != 25.5 || !cfg.AllowPlainHTTP {
		t.Fatalf("unexpected configuration: %+v", cfg)
	}
}

func strptr(value string) *string { return &value }
