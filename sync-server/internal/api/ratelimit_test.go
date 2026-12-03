package api

import (
	"fmt"
	"testing"
	"time"
)

func TestLimiterBoundsMemoryUnderDistinctIPFlood(t *testing.T) {
	now := time.Unix(1_800_000_000, 0)
	l := newLimiterWithMax(1, 20, 1_000, func() time.Time { return now })
	for i := 0; i < 50_000; i++ {
		now = now.Add(time.Microsecond)
		if !l.allow(fmt.Sprintf("2001:db8::%x", i)) {
			t.Fatalf("new ip %d unexpectedly denied", i)
		}
	}
	if len(l.buckets) > 1_000 {
		t.Fatalf("buckets exceeded cap: got %d, max 1000", len(l.buckets))
	}
}

func BenchmarkLimiterDistinctIPs(b *testing.B) {
	now := time.Unix(1_800_000_000, 0)
	l := newLimiterWithMax(1, 20, 1_000, func() time.Time { return now })
	for i := 0; b.Loop(); i++ {
		now = now.Add(time.Microsecond)
		l.allow(fmt.Sprintf("2001:db8::%x", i))
	}
}
