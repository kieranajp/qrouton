package core

import (
	"os"
	"syscall"

	"golang.org/x/sys/unix"
)

// interruptible reopens a PTY master so that closing it ends a write under way.
// Linux can leave a blocking one asleep after the child has gone.
func interruptible(file *os.File) (*os.File, error) {
	defer file.Close()
	fd, err := unix.FcntlInt(file.Fd(), unix.F_DUPFD_CLOEXEC, 0)
	if err != nil {
		return nil, err
	}
	if err := syscall.SetNonblock(fd, true); err != nil {
		_ = syscall.Close(fd)
		return nil, err
	}
	return os.NewFile(uintptr(fd), file.Name()), nil
}
