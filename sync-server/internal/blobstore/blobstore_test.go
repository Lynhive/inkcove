package blobstore

import (
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"testing"

	"mochi/sync-server/internal/ids"
)

func TestPutGetDeleteAndIntegrity(t *testing.T) {
	s, err := Open(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	vault, id := ids.New(), ids.Token()
	if err := s.Put(vault, id, []byte("one")); err != nil {
		t.Fatal(err)
	}
	data, err := s.Get(vault, id, Digest([]byte("one")))
	if err != nil || string(data) != "one" {
		t.Fatalf("%q %v", data, err)
	}
	if _, err := s.Get(vault, id, Digest([]byte("two"))); !errors.Is(err, ErrCorrupt) {
		t.Fatal("digest mismatch must be reported")
	}
	if err := s.Delete(vault, id); err != nil {
		t.Fatal(err)
	}
	if _, err := s.Get(vault, id, ""); !errors.Is(err, ErrNotFound) {
		t.Fatal("deleted")
	}
	if err := s.Delete(vault, id); err != nil {
		t.Fatal("deleting twice is fine")
	}
}

func TestAddressesMustBeValidIDs(t *testing.T) {
	s, _ := Open(t.TempDir())
	for _, bad := range [][2]string{
		{"../../etc", ids.Token()},
		{ids.New(), "../" + ids.Token()[3:]},
		{ids.New(), "ABC"},
	} {
		if err := s.Put(bad[0], bad[1], []byte("x")); err == nil {
			t.Fatalf("%v accepted", bad)
		}
	}
}

func TestWalkSkipsForeignFilesAndCleanTempRemovesLeftovers(t *testing.T) {
	root := t.TempDir()
	s, _ := Open(root)
	vault, id := ids.New(), ids.Token()
	_ = s.Put(vault, id, []byte("x"))
	_ = os.WriteFile(filepath.Join(root, "chunks", "README"), []byte("operator note"), 0o600)
	leftover := filepath.Join(root, "tmp", "put-123")
	_ = os.WriteFile(leftover, []byte("partial"), 0o600)
	var seen []string
	if err := s.Walk(func(v, i string, _ fs.FileInfo) error { seen = append(seen, v+"/"+i); return nil }); err != nil {
		t.Fatal(err)
	}
	if len(seen) != 1 || seen[0] != vault+"/"+id {
		t.Fatalf("walk: %v", seen)
	}
	_ = s.CleanTemp()
	if _, err := os.Stat(leftover); !errors.Is(err, fs.ErrNotExist) {
		t.Fatal("interrupted writes are cleaned up")
	}
}
