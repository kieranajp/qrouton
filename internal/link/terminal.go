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
// It leaves the terminal as it was, whether or not it is answered. It waits
// while in the background, where touching the terminal would suspend it.
func (t *Terminal) Ask(ctx context.Context, out io.Writer, question string) (string, error) {
	fd := int(t.File.Fd())
	continued := make(chan os.Signal, 1)
	signal.Notify(continued, syscall.SIGCONT)
	defer signal.Stop(continued)

	hidden := !yesOrNo(question)
	var before *unix.Termios
	asked := false
	defer func() {
		if !asked || !foreground(fd) {
			return
		}
		if hidden {
			// Nothing echoed the user's own.
			_, _ = io.WriteString(out, "\n")
		}
		_ = unix.IoctlSetTermios(fd, flushTermios, before)
	}()

	var line []byte
	for buffer := make([]byte, lineSize); ; {
		select {
		case <-ctx.Done():
			return "", ctx.Err()
		case <-continued:
			// The shell put echo back on while this was suspended.
			asked = false
		default:
		}
		if !foreground(fd) {
			asked = false
			time.Sleep(terminalPoll)
			continue
		}
		if !asked {
			settings, err := unix.IoctlGetTermios(fd, readTermios)
			if err != nil {
				return "", err
			}
			if before == nil {
				before = new(*settings)
			}
			if hidden {
				settings.Lflag &^= unix.ECHO | unix.ECHONL
			}
			if err := unix.IoctlSetTermios(fd, flushTermios, settings); err != nil {
				return "", err
			}
			asked, line = true, nil
			_, _ = io.WriteString(out, question)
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

func foreground(fd int) bool {
	group, err := unix.IoctlGetInt(fd, unix.TIOCGPGRP)
	return err != nil || group == unix.Getpgrp()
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
