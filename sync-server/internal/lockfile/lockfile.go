// Package lockfile takes an exclusive OS lock on the data directory so only
// one process at a time can mutate blobs (the server, gc or fsck). The OS
// releases the lock when the process exits, so a crash never leaves it stale.
package lockfile

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
)

var ErrLocked = errors.New("the data directory is in use by another inkcove-sync-server process")

type Lock struct{ file *os.File }

func Acquire(dir string) (*Lock, error) {
	f, err := os.OpenFile(filepath.Join(dir, ".lock"), os.O_CREATE|os.O_RDWR, 0o600)
	if err != nil {
		return nil, err
	}
	if err := lock(f); err != nil {
		f.Close()
		return nil, ErrLocked
	}
	_ = f.Truncate(0)
	_, _ = fmt.Fprintf(f, "%d\n", os.Getpid())
	return &Lock{file: f}, nil
}

func (l *Lock) Release() error {
	unlock(l.file)
	return l.file.Close()
}
