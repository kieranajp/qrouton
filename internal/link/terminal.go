package link

import (
	"context"
	"io"
	"os"
	"os/signal"
	"strings"
	"syscall"
	"time"

	"golang.org/x/sys/unix"
)

const (
	// terminalPoll is how soon a withdrawn question lets go of the terminal.
	terminalPoll = 100 * time.Millisecond
	lineSize     = 4 << 10
)

// Terminal answers ssh's questions as ssh itself would.
type Terminal struct{ File *os.File }

// Ask prints question and reads a line, with echo off unless it is yes or no.
// It leaves the terminal as it was, whether or not it is answered.
func (t *Terminal) Ask(ctx context.Context, out io.Writer, question string) (string, error) {
	fd := int(t.File.Fd())
	before, err := unix.IoctlGetTermios(fd, readTermios)
	if err != nil {
		return "", err
	}
	during := *before
	hidden := !yesOrNo(question)
	if hidden {
		during.Lflag &^= unix.ECHO | unix.ECHONL
	}
	continued := make(chan os.Signal, 1)
	signal.Notify(continued, syscall.SIGCONT)
	defer signal.Stop(continued)
	defer func() { _ = unix.IoctlSetTermios(fd, flushTermios, before) }()
	if err := unix.IoctlSetTermios(fd, flushTermios, &during); err != nil {
		return "", err
	}
	_, _ = io.WriteString(out, question)
	if hidden {
		// Nothing echoes the user's own.
		defer func() { _, _ = io.WriteString(out, "\n") }()
	}

	var line []byte
	for buffer := make([]byte, lineSize); ; {
		select {
		case <-ctx.Done():
			return "", ctx.Err()
		case <-continued:
			// The shell put echo back on while this was suspended.
			if err := unix.IoctlSetTermios(fd, flushTermios, &during); err != nil {
				return "", err
			}
			_, _ = io.WriteString(out, question)
		default:
		}
		ready, err := readable(fd)
		if err != nil {
			return "", err
		}
		if !ready {
			continue
		}
		n, err := unix.Read(fd, buffer)
		if err == unix.EINTR || err == unix.EAGAIN {
			continue
		}
		if err != nil {
			return "", err
		}
		line = append(line, buffer[:n]...)
		if n == 0 || line[len(line)-1] == '\n' {
			return strings.TrimRight(string(line), "\r\n"), nil
		}
	}
}

func yesOrNo(question string) bool {
	return strings.Contains(question, "(yes/no") || strings.Contains(question, "'yes'")
}

// readable uses select, because macOS's poll does not work on every terminal.
func readable(fd int) (bool, error) {
	var set unix.FdSet
	set.Set(fd)
	wait := unix.NsecToTimeval(terminalPoll.Nanoseconds())
	n, err := unix.Select(fd+1, &set, nil, nil, &wait)
	if err == unix.EINTR {
		return false, nil
	}
	return n > 0, err
}
