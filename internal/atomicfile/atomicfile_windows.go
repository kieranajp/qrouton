package atomicfile

import (
	"errors"
	"os"
	"time"

	"golang.org/x/sys/windows"
)

const (
	heldTimeout  = 2 * time.Second
	heldInterval = 5 * time.Millisecond

	wholeFile = ^uint32(0)
)

func rename(from, to string) error {
	return whileHeld(func() error { return os.Rename(from, to) })
}

func readFile(path string) (b []byte, err error) {
	err = whileHeld(func() error {
		b, err = os.ReadFile(path)
		return err
	})
	return b, err
}

// whileHeld retries do while a reader and a replacement hold the file against
// each other, which is over as soon as either is done.
func whileHeld(do func() error) error {
	deadline := time.Now().Add(heldTimeout)
	for {
		err := do()
		held := errors.Is(err, windows.ERROR_ACCESS_DENIED) || errors.Is(err, windows.ERROR_SHARING_VIOLATION)
		if !held || time.Now().After(deadline) {
			return err
		}
		time.Sleep(heldInterval)
	}
}

func lock(file *os.File) error {
	return windows.LockFileEx(windows.Handle(file.Fd()), windows.LOCKFILE_EXCLUSIVE_LOCK, 0,
		wholeFile, wholeFile, &windows.Overlapped{})
}

func unlock(file *os.File) {
	_ = windows.UnlockFileEx(windows.Handle(file.Fd()), 0, wholeFile, wholeFile, &windows.Overlapped{})
}
