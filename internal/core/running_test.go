package core

import (
	"reflect"
	"syscall"
	"testing"

	"github.com/kieranajp/qrouton/internal/agentevent"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// Catches a restart that hides something it would stop, counts what has already
// ended, or puts a tab in another session.
func TestRunningListsWhatARestartWouldStopInEachSession(t *testing.T) {
	opts, _ := testOptions(t)
	c := testWorkbench(t, newFakeClient(), opts)
	startWorkbench(t, c, opts)
	octopus := shownSession(t, c.Sessions)
	if err := startTerm(c.Term, octopus.terminal, 80, 24); err != nil {
		t.Fatal(err)
	}
	open := func(command, name string, shell bool) string {
		t.Helper()
		opts := workbench.WindowOptions{Kind: workbench.KindTerminal, Label: "tab", CommandName: name, Cwd: t.TempDir(), Command: []string{command}}
		add := c.Windows.openWindow
		if shell {
			add = c.Windows.openShell
		}
		id, err := add(octopus, opts)
		if err != nil {
			t.Fatal(err)
		}
		if err := attachTab(c.Windows, nil, id, 80, 24); err != nil {
			t.Fatal(err)
		}
		return id
	}
	open("/bin/cat", "", true)
	open("/bin/cat", "make watch", false)
	open("/bin/cat", "", false)
	ended := open("/bin/echo", "go test", false)
	waitFor(t, "the finished command", func() bool {
		done := false
		_ = c.Windows.with(ended, func(w *agentWindow) error {
			terminal, _ := w.terminal()
			done = terminal.process.Done()
			return nil
		})
		return done
	})
	if _, err := c.Windows.openWindow(octopus, workbench.WindowOptions{Kind: workbench.KindDocument, Label: "notes", Content: "x"}); err != nil {
		t.Fatal(err)
	}

	got := c.Running()
	if len(got) != 1 {
		t.Fatalf("running = %+v", got)
	}
	// What a silent runner is doing depends on when its terminal last spoke.
	got[0].State, got[0].Working = "", 0
	want := RunningSession{Slug: "octopus", Agents: 1, Shells: 1, Commands: []string{"make watch", "tab"}}
	if !reflect.DeepEqual(got[0], want) {
		t.Fatalf("running = %+v, want %+v", got[0], want)
	}

	// One that ends well takes its session's tabs with it.
	if err := syscall.Kill(ptyPid(octopus.process), syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the agent to end", func() bool { return !octopus.alive() })
	if got := c.Running(); len(got) != 1 || got[0].Agents != 0 || got[0].State != "" || got[0].Shells != 1 {
		t.Fatalf("with its agent gone = %+v", got)
	}
}

// Catches helpers left out of the count, finished ones left in it, and an agent
// that waits on its helpers said to be doing nothing.
func TestRunningCountsHelpersAndWhichAgentsAreWorking(t *testing.T) {
	t.Parallel()
	const child = "ab76fea07a9b71550"
	events := spikeEvents(t, "run3-fg-hooks")
	tracker := replayed(t, nil)
	count := func() (r RunningSession) {
		r.count(tracker.snapshot(), tracker.state())
		return r
	}
	if got := count(); got.Agents != 1 || got.Working != 0 || got.State != agentStateYourTurn {
		t.Fatalf("before any prompt = %+v", got)
	}
	at, _ := stepTo(tracker, events, 0, agentevent.HookPreToolUse, 2)
	if stateOf(t, tracker, child).State != agentStateWorking {
		t.Fatal("the helper is not working yet")
	}
	if got := count(); got.Agents != 2 || got.Working != 2 || got.State != agentStateWaitingAgents {
		t.Fatalf("with a helper working = %+v", got)
	}
	stepTo(tracker, events, at, agentevent.HookStop, 1)
	if got := count(); got.Agents != 1 || got.Working != 0 {
		t.Fatalf("once the helper finished = %+v", got)
	}
}
