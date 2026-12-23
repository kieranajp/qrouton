//go:build !windows

package atomicfile

import (
	"os"

	"golang.org/x/sys/unix"
)

func rename(from, to string) error { return os.Rename(from, to) }

func readFile(path string) ([]byte, error) { return os.ReadFile(path) }

func lock(file *os.File) error { return unix.Flock(int(file.Fd()), unix.LOCK_EX) }

// errLockHeld is tryLock finding another holder.
const errLockHeld = unix.EWOULDBLOCK

func tryLock(file *os.File) error { return unix.Flock(int(file.Fd()), unix.LOCK_EX|unix.LOCK_NB) }

func unlock(file *os.File) { _ = unix.Flock(int(file.Fd()), unix.LOCK_UN) }
