// Package atomicfile replaces a file whole, for the documents several qrouton
// processes write and poll.
package atomicfile

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"time"

	"golang.org/x/sys/unix"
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
	if err := os.Rename(tmp, path); err != nil {
		os.Remove(tmp)
		return err
	}
	return nil
}

// WithLock runs fn holding an exclusive advisory lock on path, which it creates
// if absent. The lock is per open file description, so a nested acquire from
// the same process blocks against itself.
func WithLock(path string, mode os.FileMode, fn func() error) error {
	return withLock(path, mode, fn, func(fd int) error { return unix.Flock(fd, unix.LOCK_EX) })
}

// WithLockContext is WithLock that stops waiting for the lock when ctx ends.
func WithLockContext(ctx context.Context, path string, mode os.FileMode, fn func() error) error {
	return withLock(path, mode, fn, func(fd int) error {
		for {
			err := unix.Flock(fd, unix.LOCK_EX|unix.LOCK_NB)
			if !errors.Is(err, unix.EWOULDBLOCK) {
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

func withLock(path string, mode os.FileMode, fn func() error, take func(fd int) error) error {
	for {
		file, err := os.OpenFile(path, os.O_CREATE|os.O_RDWR, mode)
		if err != nil {
			return err
		}
		if err := take(int(file.Fd())); err != nil {
			_ = file.Close()
			return err
		}
		// Whoever held it may have removed it, and a lock on that keeps nobody out.
		if !names(path, file) {
			_ = file.Close()
			continue
		}
		defer file.Close()
		defer unix.Flock(int(file.Fd()), unix.LOCK_UN)
		return fn()
	}
}

func names(path string, file *os.File) bool {
	held, err := file.Stat()
	if err != nil {
		return false
	}
	found, err := os.Stat(path)
	return err == nil && os.SameFile(held, found)
}
