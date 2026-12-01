package core

import (
	"errors"
	"os"
	"os/exec"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/creack/pty"
	"github.com/kieranajp/qrouton/internal/userscope"
	"golang.org/x/sys/unix"
)

// PTY is one child process running under a pseudo-terminal.
type PTY struct {
	mu     sync.Mutex
	file   *os.File
	cmd    *exec.Cmd
	exited chan struct{}
	code   int
	grace  time.Duration
	// drain bounds the wait for a killed group to go.
	drain  time.Duration
	signal func(pid int, sig syscall.Signal) error
	// size is read without mu, which a blocked Write holds.
	size atomic.Pointer[Size]
}

// StartPTY starts argv in a systemd scope named unit, or as given when unit is empty.
func StartPTY(argv, env []string, dir, unit string, cols, rows int) (*PTY, error) {
	if unit != "" {
		argv = userscope.Wrap(argv, unit)
	}
	cmd := exec.Command(argv[0], argv[1:]...)
	cmd.Dir, cmd.Env = dir, env
	file, err := pty.StartWithSize(cmd, &pty.Winsize{Cols: uint16(cols), Rows: uint16(rows)})
	if err != nil {
		return nil, err
	}
	p := &PTY{file: file, cmd: cmd, exited: make(chan struct{}), grace: terminateGrace, drain: terminateGrace, signal: syscall.Kill}
	p.size.Store(&Size{Cols: cols, Rows: rows})
	go func() {
		err := cmd.Wait()
		p.mu.Lock()
		p.code = exitCode(err)
		p.mu.Unlock()
		close(p.exited)
	}()
	return p, nil
}

func (p *PTY) Pump(onData func([]byte), onExit func(code int)) {
	p.mu.Lock()
	file := p.file
	p.mu.Unlock()
	if file == nil {
		return
	}
	buffer := make([]byte, ptyReadBuffer)
	for {
		n, err := file.Read(buffer)
		if n > 0 {
			onData(buffer[:n])
		}
		if err != nil {
			<-p.exited
			p.mu.Lock()
			code := p.code
			p.mu.Unlock()
			onExit(code)
			return
		}
	}
}

func (p *PTY) Done() bool {
	select {
	case <-p.exited:
		return true
	default:
		return false
	}
}

func (p *PTY) Write(data []byte) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.file == nil {
		return ErrTerminalNotStarted
	}
	_, err := p.file.Write(data)
	return err
}

// Foreground reports whether a job other than the PTY child holds the terminal.
// ok is false when the terminal could not be read.
func (p *PTY) Foreground() (busy, ok bool) {
	// A write blocked on a full terminal holds the lock; skip this read rather
	// than stall every other shell's.
	if !p.mu.TryLock() {
		return false, false
	}
	defer p.mu.Unlock()
	if p.file == nil || p.cmd == nil || p.cmd.Process == nil {
		return false, false
	}
	pgid, err := unix.IoctlGetInt(int(p.file.Fd()), unix.TIOCGPGRP)
	if err != nil || pgid == 0 {
		return false, false
	}
	return pgid != p.cmd.Process.Pid, true
}

func (p *PTY) Resize(cols, rows int) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.file == nil {
		return nil
	}
	if err := pty.Setsize(p.file, &pty.Winsize{Cols: uint16(cols), Rows: uint16(rows)}); err != nil {
		return err
	}
	p.size.Store(&Size{Cols: cols, Rows: rows})
	return nil
}

// Size is what the terminal was last sized to.
func (p *PTY) Size() *Size {
	if size := p.size.Load(); size != nil {
		return &Size{Cols: size.Cols, Rows: size.Rows}
	}
	return nil
}

// Stop ends the process tree. pty.Start puts the child in a session of its own,
// so signalling the negative pid reaches everything it spawned.
func (p *PTY) Stop() {
	p.mu.Lock()
	cmd, file := p.cmd, p.file
	p.file, p.cmd = nil, nil
	p.mu.Unlock()
	if cmd == nil || cmd.Process == nil {
		return
	}
	_ = p.signal(-cmd.Process.Pid, syscall.SIGTERM)
	select {
	case <-p.exited:
	case <-time.After(p.grace):
		_ = p.signal(-cmd.Process.Pid, syscall.SIGKILL)
		<-p.exited
	}
	_ = file.Close()
}

// StopGroup is Stop that waits for every process the child spawned to exit too,
// killing the group if any outlives the grace. ErrGroupNotDrained means one
// outlived the kill as well.
func (p *PTY) StopGroup() error {
	p.mu.Lock()
	cmd := p.cmd
	p.mu.Unlock()
	p.Stop()
	if cmd == nil || cmd.Process == nil {
		return nil
	}
	group := cmd.Process.Pid
	if groupGone(group, p.grace) {
		return nil
	}
	_ = p.signal(-group, syscall.SIGKILL)
	if !groupGone(group, p.drain) {
		return ErrGroupNotDrained
	}
	return nil
}

func groupGone(group int, within time.Duration) bool {
	deadline := time.Now().Add(within)
	for {
		// macOS answers EPERM for a group left holding only zombies.
		if err := syscall.Kill(-group, 0); errors.Is(err, syscall.ESRCH) || errors.Is(err, syscall.EPERM) {
			return true
		}
		if !time.Now().Before(deadline) {
			return false
		}
		time.Sleep(groupPollInterval)
	}
}

func exitCode(err error) int {
	if err == nil {
		return 0
	}
	var exit *exec.ExitError
	if errors.As(err, &exit) {
		return exit.ExitCode()
	}
	return -1
}
