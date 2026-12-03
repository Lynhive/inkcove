// Package blobstore keeps encrypted chunks on the local file system.
//
// Blobs are addressed by validated hex ids only; no client-supplied path ever
// reaches the file system. Writes go to a temporary file, are fsynced and then
// renamed into place, so a crash leaves either the old state or the complete
// new blob — never a torn file.
package blobstore

import (
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"sync"

	"mochi/sync-server/internal/ids"
)

var ErrNotFound = errors.New("blob not found")
var ErrCorrupt = errors.New("blob failed its integrity check")

type Store struct {
	root  string
	locks [256]sync.Mutex
}

// Lock serializes upload, existence checks and deletion of one blob address
// (striped by the first id byte). It returns the unlock function.
func (s *Store) Lock(vault, id string) func() {
	var index byte
	if len(id) >= 2 {
		index = id[0]*31 + id[1]
	}
	if len(vault) >= 1 {
		index ^= vault[0]
	}
	m := &s.locks[index]
	m.Lock()
	return m.Unlock
}

func Open(root string) (*Store, error) {
	for _, dir := range []string{root, filepath.Join(root, "chunks"), filepath.Join(root, "tmp")} {
		if err := os.MkdirAll(dir, 0o700); err != nil {
			return nil, fmt.Errorf("create blob directory: %w", err)
		}
	}
	return &Store{root: root}, nil
}

func (s *Store) path(vault, id string) (string, error) {
	if !ids.Short(vault) || !ids.Long(id) {
		return "", errors.New("invalid blob address")
	}
	return filepath.Join(s.root, "chunks", vault, id[:2], id[2:4], id), nil
}

// Digest is the SHA-256 of stored bytes, used to detect disk corruption.
func Digest(data []byte) string {
	sum := sha256.Sum256(data)
	return hex.EncodeToString(sum[:])
}

// Put stores data durably. Re-putting an existing id replaces it atomically.
func (s *Store) Put(vault, id string, data []byte) error {
	target, err := s.path(vault, id)
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(target), 0o700); err != nil {
		return err
	}
	tmp, err := os.CreateTemp(filepath.Join(s.root, "tmp"), "put-*")
	if err != nil {
		return err
	}
	tmpName := tmp.Name()
	defer os.Remove(tmpName) // no-op after a successful rename
	if _, err := tmp.Write(data); err != nil {
		tmp.Close()
		return err
	}
	if err := tmp.Sync(); err != nil {
		tmp.Close()
		return err
	}
	if err := tmp.Close(); err != nil {
		return err
	}
	if err := os.Rename(tmpName, target); err != nil {
		return err
	}
	return syncDir(filepath.Dir(target))
}

// Get reads a blob and verifies it against the digest recorded at upload.
func (s *Store) Get(vault, id, digest string) ([]byte, error) {
	target, err := s.path(vault, id)
	if err != nil {
		return nil, err
	}
	data, err := os.ReadFile(target)
	if errors.Is(err, fs.ErrNotExist) {
		return nil, ErrNotFound
	}
	if err != nil {
		return nil, err
	}
	if digest != "" && Digest(data) != digest {
		return nil, ErrCorrupt
	}
	return data, nil
}

func (s *Store) Delete(vault, id string) error {
	target, err := s.path(vault, id)
	if err != nil {
		return err
	}
	if err := os.Remove(target); err != nil && !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	return nil
}

// Walk visits every stored blob; used by fsck to find orphans.
func (s *Store) Walk(visit func(vault, id string, info fs.FileInfo) error) error {
	base := filepath.Join(s.root, "chunks")
	return filepath.WalkDir(base, func(path string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() {
			return err
		}
		rel, err := filepath.Rel(base, path)
		if err != nil {
			return err
		}
		parts := strings.Split(filepath.ToSlash(rel), "/")
		if len(parts) != 4 || !ids.Short(parts[0]) || !ids.Long(parts[3]) {
			return nil // not ours; fsck never touches unknown files
		}
		info, err := entry.Info()
		if err != nil {
			return err
		}
		return visit(parts[0], parts[3], info)
	})
}

// CleanTemp removes leftovers of interrupted writes.
func (s *Store) CleanTemp() error {
	dir := filepath.Join(s.root, "tmp")
	entries, err := os.ReadDir(dir)
	if err != nil {
		return err
	}
	for _, entry := range entries {
		if strings.HasPrefix(entry.Name(), "put-") {
			_ = os.Remove(filepath.Join(dir, entry.Name()))
		}
	}
	return nil
}

func syncDir(dir string) error {
	if runtime.GOOS == "windows" {
		return nil // directories cannot be fsynced on Windows; NTFS journals renames
	}
	f, err := os.Open(dir)
	if err != nil {
		return err
	}
	defer f.Close()
	return f.Sync()
}
