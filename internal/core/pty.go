package core

import (
	"sync"
	"sync/atomic"
	"time"
)

// PTY is one child process running under a pseudo-terminal.
type PTY struct {
	// writing orders input. A write blocks while the child reads nothing, so
	// it never holds mu.
	writing sync.Mutex

	mu   sync.Mutex
	file terminalFile
	ptyChild
	exited chan struct{}
	result processExit
	grace  time.Duration
	// drain bounds the wait for a killed group to go.
	drain time.Duration
	size  atomic.Pointer[Size]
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

func (p *PTY) Resize(cols, rows int) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.file == nil {
		return nil
	}
	if err := resizeTerminal(p.file, cols, rows); err != nil {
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

type processExit struct {
	code    int
	stopped bool
}

func (e processExit) ExitCode() int { return e.code }
