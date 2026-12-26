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
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/userscope"
	"golang.org/x/sys/unix"
)

// PTY is one child process running under a pseudo-terminal.
type PTY struct {
	// writing orders input. A write blocks while the child reads nothing, so
	// it never holds mu.
	writing sync.Mutex

	mu     sync.Mutex
	file   *os.File
	cmd    *exec.Cmd
	exited chan struct{}
	result processExit
	grace  time.Duration
	// drain bounds the wait for a killed group to go.
	drain  time.Duration
	signal func(pid int, sig syscall.Signal) error
	size   atomic.Pointer[Size]
}

// StartPTY starts argv in a systemd scope named unit, or as given when unit is empty.
func StartPTY(argv, env []string, dir, unit string, cols, rows int) (*PTY, error) {
	if unit != "" {
		argv = userscope.Wrap(argv, unit)
	}
	cmd := exec.Command(argv[0], argv[1:]...)
	cmd.Dir, cmd.Env = dir, env
	if path, err := environ.LookPath(argv[0]); err == nil {
		cmd.Path, cmd.Err = path, nil
	}
	file, err := pty.StartWithSize(cmd, &pty.Winsize{Cols: uint16(cols), Rows: uint16(rows)})
	if err != nil {
		return nil, err
	}
	file, err = interruptible(file)
	if err != nil {
		_ = syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL)
		_ = cmd.Wait()
		return nil, err
	}
	p := &PTY{file: file, cmd: cmd, exited: make(chan struct{}), grace: terminateGrace, drain: terminateGrace, signal: syscall.Kill}
	p.size.Store(&Size{Cols: cols, Rows: rows})
	go func() {
		err := cmd.Wait()
		p.mu.Lock()
		p.result = processResult(err)
		p.mu.Unlock()
		close(p.exited)
	}()
	return p, nil
}

func (p *PTY) Pump(onData func([]byte), onExit func(processExit)) {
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
			result := p.result
			p.mu.Unlock()
			onExit(result)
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
	p.writing.Lock()
	defer p.writing.Unlock()
	p.mu.Lock()
	file := p.file
	p.mu.Unlock()
	if file == nil {
		return ErrTerminalNotStarted
	}
	_, err := file.Write(data)
	return err
}

// Foreground reports whether a job other than the PTY child holds the terminal.
// ok is false when the terminal could not be read.
func (p *PTY) Foreground() (busy, ok bool) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.file == nil || p.cmd == nil || p.cmd.Process == nil {
		return false, false
	}
	var pgid int
	err := withDescriptor(p.file, func(fd int) (err error) {
		pgid, err = unix.IoctlGetInt(fd, unix.TIOCGPGRP)
		return err
	})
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
	err := withDescriptor(p.file, func(fd int) error {
		return unix.IoctlSetWinsize(fd, unix.TIOCSWINSZ, &unix.Winsize{Col: uint16(cols), Row: uint16(rows)})
	})
	if err != nil {
		return err
	}
	p.size.Store(&Size{Cols: cols, Rows: rows})
	return nil
}

// withDescriptor reaches the descriptor without Fd, which would make its writes
// uninterruptible again.
func withDescriptor(file *os.File, call func(fd int) error) error {
	conn, err := file.SyscallConn()
	if err != nil {
		return err
	}
	var called error
	if err := conn.Control(func(fd uintptr) { called = call(int(fd)) }); err != nil {
		return err
	}
	return called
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

type processExit struct {
	code    int
	stopped bool
}

func processResult(err error) processExit {
	if err == nil {
		return processExit{}
	}
	var exit *exec.ExitError
	if errors.As(err, &exit) {
		status, _ := exit.Sys().(syscall.WaitStatus)
		return processExit{code: exit.ExitCode(), stopped: status.Signaled()}
	}
	return processExit{code: -1}
}
