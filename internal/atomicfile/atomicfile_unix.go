//go:build !windows

package atomicfile

import (
	"os"

	"golang.org/x/sys/unix"
)

func rename(from, to string) error { return os.Rename(from, to) }

func lock(file *os.File) error { return unix.Flock(int(file.Fd()), unix.LOCK_EX) }

func unlock(file *os.File) { _ = unix.Flock(int(file.Fd()), unix.LOCK_UN) }
