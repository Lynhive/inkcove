package main

import (
	"context"
	"io"
	"log/slog"
	"net"
	"path/filepath"
	"testing"
	"time"

	"mochi/sync-server/internal/blobstore"
	"mochi/sync-server/internal/config"
	"mochi/sync-server/internal/gc"
	"mochi/sync-server/internal/metrics"
	"mochi/sync-server/internal/store"
)

func TestServeShutsDownMetricsAndGCOnListenFailure(t *testing.T) {
	// Occupy a local TCP port so httpServer.ListenAndServe fails immediately.
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer ln.Close()

	dir := t.TempDir()
	st, err := store.Open(context.Background(), filepath.Join(dir, "db"))
	if err != nil {
		t.Fatal(err)
	}
	defer st.Close()
	blobs, err := blobstore.Open(filepath.Join(dir, "blobs"))
	if err != nil {
		t.Fatal(err)
	}
	reg := metrics.New()
	log := slog.New(slog.NewTextHandler(io.Discard, nil))
	collector := &gc.Collector{
		Store:     st,
		Blobs:     blobs,
		Metrics:   reg,
		Log:       log,
		Retention: 24 * time.Hour,
		Grace:     time.Hour,
	}
	cfg := config.Config{
		DataDir:        dir,
		Listen:         ln.Addr().String(),
		AllowPlainHTTP: true,
		MetricsListen:  "127.0.0.1:0",
		GCInterval:     time.Minute,
		ShutdownGrace:  2 * time.Second,
		MaxNonces:      1000,
		DeviceRate:     50,
		DeviceBurst:    100,
		AnonRate:       1,
		AnonBurst:      20,
		Limits:         config.DefaultLimits(),
	}

	// Serve must fail cleanly, shut down metricsServer, and await collector.Run
	// before returning so st.Close() cannot race active GC.
	done := make(chan error, 1)
	go func() {
		done <- serve(context.Background(), cfg, st, blobs, reg, collector, log)
	}()
	select {
	case err := <-done:
		if err == nil {
			t.Fatal("expected listen error on occupied port")
		}
	case <-time.After(5 * time.Second):
		t.Fatal("serve hung instead of shutting down cleanly on listen failure")
	}
}
