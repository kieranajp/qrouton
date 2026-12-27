package remote

import (
	"io"
	"net"
	"os"
)

// terminate is a kill, since there is no SIGTERM to send.
func terminate(process *os.Process) error { return process.Kill() }

// pipe joins conn to a child's stdin and stdout. A child cannot be handed a
// socket here, and gRPC needs deadlines that a plain pipe lacks.
func pipe() (conn net.Conn, stdin, stdout *os.File, err error) {
	stdin, toChild, err := os.Pipe()
	if err != nil {
		return nil, nil, nil, err
	}
	fromChild, stdout, err := os.Pipe()
	if err != nil {
		_ = stdin.Close()
		_ = toChild.Close()
		return nil, nil, nil, err
	}
	conn, far := net.Pipe()
	go func() {
		_, _ = io.Copy(toChild, far)
		_ = toChild.Close()
	}()
	go func() {
		_, _ = io.Copy(far, fromChild)
		_ = far.Close()
		_ = fromChild.Close()
	}()
	return conn, stdin, stdout, nil
}
