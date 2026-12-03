package api

import (
	"math"
	"sync"
	"time"
)

// limiter is a bounded set of token buckets keyed by device id or client IP.
type limiter struct {
	mu      sync.Mutex
	rate    float64
	burst   float64
	max     int
	now     func() time.Time
	buckets map[string]*bucket
	sweep   time.Time
}

type bucket struct {
	tokens float64
	last   time.Time
}

const (
	maxBuckets       = 100_000
	evictSampleLimit = 8
)

func newLimiter(rate float64, burst int, now func() time.Time) *limiter {
	return newLimiterWithMax(rate, burst, maxBuckets, now)
}

func newLimiterWithMax(rate float64, burst, max int, now func() time.Time) *limiter {
	if max < 1 {
		max = 1
	}
	return &limiter{
		rate:    rate,
		burst:   float64(burst),
		max:     max,
		now:     now,
		buckets: map[string]*bucket{},
	}
}

func (l *limiter) refill(key string) *bucket {
	now := l.now()
	if now.Sub(l.sweep) > time.Minute || (len(l.buckets) >= l.max && now.Sub(l.sweep) >= time.Second) {
		// Full buckets carry no state worth keeping.
		for k, b := range l.buckets {
			if b.tokens+now.Sub(b.last).Seconds()*l.rate >= l.burst {
				delete(l.buckets, k)
			}
		}
		l.sweep = now
	}
	b := l.buckets[key]
	if b == nil {
		// Evict the stalest sampled entry when saturated so memory and lookup cost stay O(1).
		for len(l.buckets) >= l.max {
			var oldestKey string
			var oldestTime time.Time
			sampled := 0
			for k, candidate := range l.buckets {
				if sampled == 0 || candidate.last.Before(oldestTime) {
					oldestKey = k
					oldestTime = candidate.last
				}
				sampled++
				if sampled >= evictSampleLimit {
					break
				}
			}
			delete(l.buckets, oldestKey)
		}
		b = &bucket{tokens: l.burst, last: now}
		l.buckets[key] = b
	}
	b.tokens = math.Min(l.burst, b.tokens+now.Sub(b.last).Seconds()*l.rate)
	b.last = now
	return b
}

// allow consumes one token if available.
func (l *limiter) allow(key string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	b := l.refill(key)
	if b.tokens < 1 {
		return false
	}
	b.tokens--
	return true
}

// exhausted reports whether the bucket is empty without consuming.
func (l *limiter) exhausted(key string) bool {
	l.mu.Lock()
	defer l.mu.Unlock()
	if _, ok := l.buckets[key]; !ok {
		return false
	}
	return l.refill(key).tokens < 1
}

func (l *limiter) retryAfter(key string) time.Duration {
	l.mu.Lock()
	defer l.mu.Unlock()
	b := l.refill(key)
	if b.tokens >= 1 {
		return 0
	}
	return time.Duration((1 - b.tokens) / l.rate * float64(time.Second))
}
