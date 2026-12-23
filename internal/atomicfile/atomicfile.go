// Package atomicfile replaces a file whole, for the documents several qrouton
// processes write and poll.
package atomicfile

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"time"
)

// tmpSuffix ends the name of a staging file.
const tmpSuffix = ".tmp"

// Replace uses a unique temporary file so concurrent writers cannot share staged bytes.
func Replace(path string, b []byte, mode os.FileMode) error {
	f, err := os.CreateTemp(filepath.Dir(path), filepath.Base(path)+".*"+tmpSuffix)
	if err != nil {
		return err
	}
	tmp := f.Name()
	if _, err := f.Write(b); err != nil {
		f.Close()
		os.Remove(tmp)
		return err
	}
	if err := f.Chmod(mode); err != nil {
		f.Close()
		os.Remove(tmp)
		return err
	}
	if err := f.Sync(); err != nil {
		f.Close()
		os.Remove(tmp)
		return err
	}
	if err := f.Close(); err != nil {
		os.Remove(tmp)
		return err
	}
	if err := rename(tmp, path); err != nil {
		os.Remove(tmp)
		return err
	}
	return nil
}

// Read returns a file Replace writes. A plain read can fail on Windows while the
// replacement lands.
func Read(path string) ([]byte, error) { return readFile(path) }

// WithLock runs fn holding an exclusive advisory lock on path, which it creates
// if absent. The lock is per open file description, so a nested acquire from
// the same process blocks against itself.
func WithLock(path string, mode os.FileMode, fn func() error) error {
	return withLock(path, mode, fn, lock)
}

// WithLockContext is WithLock that stops waiting for the lock when ctx ends.
func WithLockContext(ctx context.Context, path string, mode os.FileMode, fn func() error) error {
	return withLock(path, mode, fn, func(file *os.File) error {
		for {
			err := tryLock(file)
			if !errors.Is(err, errLockHeld) {
				return err
			}
			select {
			case <-ctx.Done():
				return ctx.Err()
			case <-time.After(lockPollInterval):
			}
		}
	})
}

const lockPollInterval = 25 * time.Millisecond

func withLock(path string, mode os.FileMode, fn func() error, take func(*os.File) error) error {
	file, err := os.OpenFile(path, os.O_CREATE|os.O_RDWR, mode)
	if err != nil {
		return err
	}
	defer file.Close()
	if err := take(file); err != nil {
		return err
	}
	defer unlock(file)
	return fn()
}
