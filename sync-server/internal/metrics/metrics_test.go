package metrics

import (
	"bytes"
	"strings"
	"testing"
	"time"
)

type reentrantWriter struct {
	buf bytes.Buffer
	reg *Registry
}

func (w *reentrantWriter) Write(p []byte) (int, error) {
	// If Registry.Write held r.mu while writing to w, this would deadlock.
	w.reg.Add("reentrant_total", "Test counter.", 1)
	return w.buf.Write(p)
}

func TestWriteReleasesLockBeforeWritingOutput(t *testing.T) {
	reg := New()
	reg.Add("test_counter_total", "Test counter.", 2, "route", "GET /healthz")
	reg.ObserveRequest("GET /healthz", 200, 10*time.Millisecond)
	reg.Gauge("test_gauge", "Test gauge.", func() float64 {
		// Gauge evaluation should also not deadlock on r.mu.
		reg.Add("gauge_eval_total", "Evaluated.", 1)
		return 42
	})

	w := &reentrantWriter{reg: reg}
	reg.Write(w)
	out := w.buf.String()
	for _, want := range []string{
		`test_counter_total{route="GET /healthz"} 2`,
		`mochi_sync_http_request_duration_seconds_count{route="GET /healthz"} 1`,
		`test_gauge 42`,
	} {
		if !strings.Contains(out, want) {
			t.Fatalf("missing %q in metrics output:\n%s", want, out)
		}
	}
}
