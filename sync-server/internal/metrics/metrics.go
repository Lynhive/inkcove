// Package metrics exposes counters and latency histograms in the Prometheus
// text format without third-party dependencies. Labels are fixed route
// patterns and status classes only, never ids.
package metrics

import (
	"bytes"
	"fmt"
	"io"
	"net/http"
	"sort"
	"strings"
	"sync"
	"time"
)

var buckets = []float64{0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1, 2.5, 5, 10}

type histogram struct {
	counts []uint64
	sum    float64
	total  uint64
}

type Registry struct {
	mu         sync.Mutex
	counters   map[string]map[string]float64 // name -> rendered labels -> value
	histograms map[string]*histogram         // rendered labels -> histogram
	gauges     map[string]func() float64
	help       map[string]string
}

func New() *Registry {
	return &Registry{
		counters:   map[string]map[string]float64{},
		histograms: map[string]*histogram{},
		gauges:     map[string]func() float64{},
		help:       map[string]string{},
	}
}

func labels(pairs ...string) string {
	if len(pairs) == 0 {
		return ""
	}
	parts := make([]string, 0, len(pairs)/2)
	for i := 0; i+1 < len(pairs); i += 2 {
		value := strings.NewReplacer(`\`, `\\`, `"`, `\"`, "\n", `\n`).Replace(pairs[i+1])
		parts = append(parts, fmt.Sprintf(`%s="%s"`, pairs[i], value))
	}
	return "{" + strings.Join(parts, ",") + "}"
}

// Add increments a counter; pairs are label name/value pairs.
func (r *Registry) Add(name, help string, delta float64, pairs ...string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.help[name] = help
	series := r.counters[name]
	if series == nil {
		series = map[string]float64{}
		r.counters[name] = series
	}
	series[labels(pairs...)] += delta
}

// Gauge registers a value computed at scrape time.
func (r *Registry) Gauge(name, help string, read func() float64) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.help[name] = help
	r.gauges[name] = read
}

// ObserveRequest records one HTTP request.
func (r *Registry) ObserveRequest(route string, status int, elapsed time.Duration) {
	class := fmt.Sprintf("%dxx", status/100)
	r.Add("mochi_sync_http_requests_total", "HTTP requests by route and status class.", 1,
		"route", route, "status", class)
	r.mu.Lock()
	defer r.mu.Unlock()
	key := labels("route", route)
	h := r.histograms[key]
	if h == nil {
		h = &histogram{counts: make([]uint64, len(buckets))}
		r.histograms[key] = h
	}
	seconds := elapsed.Seconds()
	for i, bound := range buckets {
		if seconds <= bound {
			h.counts[i]++
		}
	}
	h.sum += seconds
	h.total++
}

func (r *Registry) Write(w io.Writer) {
	var buf bytes.Buffer
	type gaugeEntry struct {
		name string
		help string
		read func() float64
	}
	var gaugeList []gaugeEntry

	r.mu.Lock()
	names := make([]string, 0, len(r.counters))
	for name := range r.counters {
		names = append(names, name)
	}
	sort.Strings(names)
	for _, name := range names {
		fmt.Fprintf(&buf, "# HELP %s %s\n# TYPE %s counter\n", name, r.help[name], name)
		series := r.counters[name]
		keys := make([]string, 0, len(series))
		for k := range series {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		for _, k := range keys {
			fmt.Fprintf(&buf, "%s%s %g\n", name, k, series[k])
		}
	}
	gauges := make([]string, 0, len(r.gauges))
	for name := range r.gauges {
		gauges = append(gauges, name)
	}
	sort.Strings(gauges)
	for _, name := range gauges {
		gaugeList = append(gaugeList, gaugeEntry{name: name, help: r.help[name], read: r.gauges[name]})
	}
	const hname = "mochi_sync_http_request_duration_seconds"
	fmt.Fprintf(&buf, "# HELP %s Request latency.\n# TYPE %s histogram\n", hname, hname)
	keys := make([]string, 0, len(r.histograms))
	for k := range r.histograms {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	for _, k := range keys {
		h := r.histograms[k]
		inner := strings.TrimSuffix(strings.TrimPrefix(k, "{"), "}")
		for i, bound := range buckets {
			fmt.Fprintf(&buf, "%s_bucket{%s,le=\"%g\"} %d\n", hname, inner, bound, h.counts[i])
		}
		fmt.Fprintf(&buf, "%s_bucket{%s,le=\"+Inf\"} %d\n", hname, inner, h.total)
		fmt.Fprintf(&buf, "%s_sum%s %g\n%s_count%s %d\n", hname, k, h.sum, hname, k, h.total)
	}
	r.mu.Unlock()

	for _, g := range gaugeList {
		fmt.Fprintf(&buf, "# HELP %s %s\n# TYPE %s gauge\n%s %g\n", g.name, g.help, g.name, g.name, g.read())
	}
	_, _ = w.Write(buf.Bytes())
}

func (r *Registry) Handler() http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set("Content-Type", "text/plain; version=0.0.4")
		r.Write(w)
	})
}
