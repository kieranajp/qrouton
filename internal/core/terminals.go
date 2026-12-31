package core

import (
	"context"
	"time"

	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/userscope"
)

type terminals struct {
	events   Events
	registry *registry
	sample   func(*PTY) (busy, ok bool)
	// scoped starts each tab in a systemd user scope of its own.
	scoped bool
}

func newTerminals(events Events, reg *registry) *terminals {
	return &terminals{events: events, registry: reg, sample: (*PTY).Foreground}
}

func (t *terminals) drive(id string, size Size) error {
	terminal, started, err := t.fork(id, &size, true)
	if err != nil || started || terminal.process.Done() {
		return err
	}
	return terminal.process.Resize(size.Cols, size.Rows)
}

// launch forks a terminal window's command unless it already has a process.
func (t *terminals) launch(id string, cols, rows int) error {
	_, _, err := t.fork(id, &Size{Cols: cols, Rows: rows}, false)
	return err
}

// fork starts the command at size unless it already has a process; a nil size
// starts nothing.
func (t *terminals) fork(id string, size *Size, served bool) (*terminalContent, bool, error) {
	var started *PTY
	var terminal *terminalContent
	err := t.registry.with(id, func(window *agentWindow) error {
		// A document has no command, and a client that asks anyway must not take the
		// workbench down with it.
		content, ok := window.terminal()
		if !ok {
			return ErrNotATerminal
		}
		terminal = content
		if content.process != nil {
			return nil
		}
		if size == nil {
			return nil
		}
		if t.registry.sessions.retiring.Load() {
			return ErrShuttingDown
		}
		unit := ""
		if t.scoped {
			unit = userscope.TabUnit()
		}
		process, err := StartPTY(window.opts.Command, terminalEnv(), window.opts.Cwd, unit, size.Cols, size.Rows)
		if err != nil {
			return err
		}
		content.process = process
		content.served = served
		started = process
		return nil
	})
	if err != nil || started == nil {
		return terminal, false, err
	}
	go started.Pump(
		func(b []byte) {
			terminal.stream.publish(b, func(out Output) { t.events.TerminalOutput(TerminalTab, id, out) })
		},
		func(result processExit) { t.exited(id, result) },
	)
	return terminal, true, nil
}

func (t *terminals) attach(id string, from *uint64, deliver Deliver) error {
	terminal, _, err := t.fork(id, nil, false)
	if err != nil {
		return err
	}
	return terminal.stream.attach(from, func(out Output) error {
		var err error
		if out.ExitCode, err = t.exitOf(id, terminal); err != nil {
			return err
		}
		deliver(out)
		return nil
	})
}

func (t *terminals) exitOf(id string, terminal *terminalContent) (code *int, err error) {
	err = t.registry.with(id, func(window *agentWindow) error {
		if content, ok := window.terminal(); !ok || content != terminal {
			return noSuchWindow(id)
		}
		code = terminal.state().ExitCode
		return nil
	})
	return code, err
}

func (t *terminals) catchUp(id string, fill Fill) error {
	terminal, _, err := t.fork(id, nil, false)
	if err != nil {
		return err
	}
	return terminal.stream.catchUp(func() (*int, error) { return t.exitOf(id, terminal) }, fill)
}

// serve replays a running terminal to the first client that drives it. Its
// program may still be waiting on a query only a driver can answer.
func (t *terminals) serve(id string, deliver Deliver) error {
	var terminal *terminalContent
	unserved := func() bool {
		waiting := false
		_ = t.registry.with(id, func(window *agentWindow) error {
			content, ok := window.terminal()
			terminal, waiting = content, ok && !content.served && content.process != nil && !content.process.Done()
			return nil
		})
		return waiting
	}
	if !unserved() {
		return nil
	}
	return terminal.stream.attach(nil, func(out Output) error {
		if !unserved() {
			return nil
		}
		out.First, out.Reset = true, true
		if !deliver(out) {
			return nil
		}
		_ = t.registry.with(id, func(*agentWindow) error {
			terminal.served = true
			return nil
		})
		return nil
	})
}

func (t *terminals) write(id string, data []byte) error {
	process, err := t.process(id)
	if err != nil {
		return err
	}
	if process == nil {
		return ErrTerminalNotStarted
	}
	return process.Write(data)
}

func (t *terminals) resize(id string, cols, rows int) error {
	process, err := t.process(id)
	if err != nil || process == nil {
		return nil
	}
	return process.Resize(cols, rows)
}

func (t *terminals) process(id string) (*PTY, error) {
	var process *PTY
	err := t.registry.with(id, func(window *agentWindow) error {
		if terminal, ok := window.terminal(); ok {
			process = terminal.process
		}
		return nil
	})
	return process, err
}

func (t *terminals) exited(id string, result processExit) {
	var terminal *terminalContent
	if err := t.registry.with(id, func(window *agentWindow) error {
		var ok bool
		terminal, ok = window.terminal()
		if !ok {
			return ErrNotATerminal
		}
		return nil
	}); err != nil {
		return
	}
	var owner *SessionState
	var closeOnExit bool
	var err error
	terminal.stream.ordered(func() {
		err = t.registry.with(id, func(window *agentWindow) error {
			if content, ok := window.terminal(); !ok || content != terminal {
				return noSuchWindow(id)
			}
			terminal.exit = &result
			owner, closeOnExit = window.session, window.opts.CloseOnExit
			return nil
		})
		if err == nil {
			t.events.TerminalExit(TerminalTab, id, result.code)
		}
	})
	if err != nil {
		return
	}
	if result.code == 0 && closeOnExit {
		t.registry.discard(id)
		return
	}
	t.registry.announce(owner)
}

func (t *terminals) watchForeground(ctx context.Context) {
	ticker := time.NewTicker(foregroundInterval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			t.pollForeground()
		}
	}
}

func (t *terminals) pollForeground() {
	shells := map[string]*PTY{}
	t.registry.each(func(id string, window *agentWindow) {
		if terminal, ok := window.terminal(); ok && terminal.foreground && terminal.process != nil && terminal.exit == nil {
			shells[id] = terminal.process
		}
	})
	changed := map[*SessionState]bool{}
	for id, process := range shells {
		busy, ok := t.sample(process)
		if !ok {
			continue
		}
		_ = t.registry.with(id, func(window *agentWindow) error {
			if terminal, ok := window.terminal(); ok && terminal.exit == nil && terminal.busy != busy {
				terminal.busy = busy
				changed[window.session] = true
			}
			return nil
		})
	}
	for owner := range changed {
		t.registry.announce(owner)
	}
}

func terminalEnv() []string { return WithTerminalEnv(environ.Environ()) }
