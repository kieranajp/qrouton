//go:build !windows

package remote

import (
	"net"
	"os"
	"syscall"
)

func terminate(process *os.Process) error { return process.Signal(syscall.SIGTERM) }

// pipe joins conn to a child's stdin and stdout, which are one socket here. gRPC
// needs deadlines on conn.
func pipe() (conn net.Conn, stdin, stdout *os.File, err error) {
	syscall.ForkLock.RLock()
	fds, err := syscall.Socketpair(syscall.AF_UNIX, syscall.SOCK_STREAM, 0)
	if err == nil {
		syscall.CloseOnExec(fds[0])
		syscall.CloseOnExec(fds[1])
	}
	syscall.ForkLock.RUnlock()
	if err != nil {
		return nil, nil, nil, err
	}
	ours, theirs := os.NewFile(uintptr(fds[0]), "ssh"), os.NewFile(uintptr(fds[1]), "ssh")
	defer ours.Close()
	conn, err = net.FileConn(ours)
	if err != nil {
		_ = theirs.Close()
		return nil, nil, nil, err
	}
	return conn, theirs, theirs, nil
}
