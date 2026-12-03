// Package gc applies retention and deletes unreferenced chunks.
//
// Order matters for crash safety: chunk rows are deleted in a transaction
// first, then blobs are removed under the blob lock after re-checking that no
// upload re-created the row meanwhile. A crash in between leaves orphan files,
// which fsck reports and removes; it never leaves rows pointing at nothing.
package gc

import (
	"context"
	"errors"
	"io/fs"
	"log/slog"
	"time"

	"mochi/sync-server/internal/blobstore"
	"mochi/sync-server/internal/metrics"
	"mochi/sync-server/internal/store"
)

type Collector struct {
	Store     *store.Store
	Blobs     *blobstore.Store
	Metrics   *metrics.Registry
	Log       *slog.Logger
	Retention time.Duration
	Grace     time.Duration
	// RecordAge bounds how long idempotency records and expired tokens stay.
	RecordAge time.Duration
}

const batch = 500

type Result struct {
	Revisions int
	Chunks    int
}

// Once runs one complete collection pass.
func (c *Collector) Once(ctx context.Context) (Result, error) {
	var result Result
	for {
		n, err := c.Store.PruneRevisions(ctx, c.Retention, batch)
		if err != nil {
			return result, err
		}
		result.Revisions += n
		if n < batch {
			break
		}
	}
	for {
		victims, err := c.Store.CollectChunks(ctx, c.Grace, batch)
		if err != nil {
			return result, err
		}
		for _, v := range victims {
			if err := c.deleteBlob(ctx, v); err != nil {
				return result, err
			}
		}
		result.Chunks += len(victims)
		if len(victims) < batch {
			break
		}
	}
	age := c.RecordAge
	if age <= 0 {
		age = 30 * 24 * time.Hour
	}
	if err := c.Store.ExpireRecords(ctx, age); err != nil {
		return result, err
	}
	if c.Metrics != nil {
		c.Metrics.Add("mochi_sync_gc_revisions_pruned_total", "Superseded revisions removed by retention.", float64(result.Revisions))
		c.Metrics.Add("mochi_sync_gc_chunks_deleted_total", "Unreferenced chunks deleted.", float64(result.Chunks))
	}
	return result, nil
}

func (c *Collector) deleteBlob(ctx context.Context, addr store.ChunkAddress) error {
	unlock := c.Blobs.Lock(addr.Vault, addr.ID)
	defer unlock()
	exists, err := c.Store.ChunkExists(ctx, addr.Vault, addr.ID)
	if err != nil || exists {
		return err // re-uploaded after collection: keep the new blob
	}
	return c.Blobs.Delete(addr.Vault, addr.ID)
}

// Run collects periodically until ctx is canceled.
func (c *Collector) Run(ctx context.Context, every time.Duration) {
	ticker := time.NewTicker(every)
	defer ticker.Stop()
	for {
		start := time.Now()
		result, err := c.Once(ctx)
		if err != nil && !errors.Is(err, context.Canceled) {
			c.Log.Error("garbage collection failed", "err", err)
		} else if result.Revisions+result.Chunks > 0 {
			c.Log.Info("garbage collection", "revisions", result.Revisions, "chunks", result.Chunks,
				"ms", time.Since(start).Milliseconds())
		}
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
	}
}

// Fsck verifies that every chunk record has an intact blob and finds blobs
// without records. With repair it deletes orphans older than the grace period
// and recomputes reference counts and usage.
func (c *Collector) Fsck(ctx context.Context, repair bool) (store.FsckReport, []string, error) {
	report := store.FsckReport{MissingBlobs: []string{}, CorruptBlobs: []string{}}
	known := map[store.ChunkAddress]bool{}
	err := c.Store.AllChunks(ctx, func(vault, id, digest string) error {
		report.Chunks++
		known[store.ChunkAddress{Vault: vault, ID: id}] = true
		_, err := c.Blobs.Get(vault, id, digest)
		switch {
		case errors.Is(err, blobstore.ErrNotFound):
			report.MissingBlobs = append(report.MissingBlobs, vault+"/"+id)
		case errors.Is(err, blobstore.ErrCorrupt):
			report.CorruptBlobs = append(report.CorruptBlobs, vault+"/"+id)
		case err != nil:
			return err
		}
		return nil
	})
	if err != nil {
		return report, nil, err
	}
	var orphans []string
	cutoff := time.Now().Add(-c.Grace)
	err = c.Blobs.Walk(func(vault, id string, info fs.FileInfo) error {
		if known[store.ChunkAddress{Vault: vault, ID: id}] {
			return nil
		}
		orphans = append(orphans, vault+"/"+id)
		if repair && info.ModTime().Before(cutoff) {
			unlock := c.Blobs.Lock(vault, id)
			defer unlock()
			if exists, err := c.Store.ChunkExists(ctx, vault, id); err != nil || exists {
				return err
			}
			return c.Blobs.Delete(vault, id)
		}
		return nil
	})
	if err != nil {
		return report, orphans, err
	}
	report.RefMismatches, report.UsageFixed, err = c.Store.RepairCounters(ctx, repair)
	if repair {
		_ = c.Blobs.CleanTemp()
	}
	return report, orphans, err
}
