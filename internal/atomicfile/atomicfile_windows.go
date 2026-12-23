package atomicfile

import (
	"errors"
	"os"
	"time"

	"golang.org/x/sys/windows"
)

const (
	renameTimeout  = 2 * time.Second
	renameInterval = 5 * time.Millisecond

	wholeFile = ^uint32(0)
)

// rename retries while another process has the target open, which fails a
// replacement here and is over as soon as that reader is done.
func rename(from, to string) error {
	deadline := time.Now().Add(renameTimeout)
	for {
		err := os.Rename(from, to)
		held := errors.Is(err, windows.ERROR_ACCESS_DENIED) || errors.Is(err, windows.ERROR_SHARING_VIOLATION)
		if !held || time.Now().After(deadline) {
			return err
		}
		time.Sleep(renameInterval)
	}
}

func lock(file *os.File) error {
	return windows.LockFileEx(windows.Handle(file.Fd()), windows.LOCKFILE_EXCLUSIVE_LOCK, 0,
		wholeFile, wholeFile, &windows.Overlapped{})
}

func unlock(file *os.File) {
	_ = windows.UnlockFileEx(windows.Handle(file.Fd()), 0, wholeFile, wholeFile, &windows.Overlapped{})
}
