package core

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

// deafRunner is a supervisor that dies on SIGTERM and a runner that ignores it.
// Each runner lists itself in pids, and any earlier one still alive in overlaps.
func deafRunner(t *testing.T) (argv []string, pids, overlaps string) {
	t.Helper()
	dir := t.TempDir()
	pids, overlaps = filepath.Join(dir, "pids"), filepath.Join(dir, "overlaps")
	runner, supervisor := filepath.Join(dir, "runner"), filepath.Join(dir, "supervisor")
	for path, body := range map[string]string{
		runner: fmt.Sprintf(`trap '' TERM HUP
for pid in $(cat %[1]q 2>/dev/null); do kill -0 "$pid" 2>/dev/null && echo "$pid" >> %[2]q; done
echo $$ >> %[1]q
while :; do sleep 0.05; done
`, pids, overlaps),
		supervisor: fmt.Sprintf("mkdir -p %[1]s\necho $$ > %[2]s\n/bin/sh %[3]q &\nwait\n",
			filepath.Dir(sessionpaths.AgentPID(".")), sessionpaths.AgentPID("."), runner),
	} {
		if err := os.WriteFile(path, []byte(body), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	t.Cleanup(func() {
		for _, pid := range runnersIn(pids) {
			_ = syscall.Kill(pid, syscall.SIGKILL)
		}
	})
	return []string{"/bin/sh", supervisor}, pids, overlaps
}

func runnersIn(path string) (pids []int) {
	body, _ := os.ReadFile(path)
	for _, field := range strings.Fields(string(body)) {
		if pid, err := strconv.Atoi(field); err == nil {
			pids = append(pids, pid)
		}
	}
	return pids
}

func awaitRunners(t *testing.T, pids string, n int) []int {
	t.Helper()
	waitFor(t, fmt.Sprintf("runner %d", n), func() bool { return len(runnersIn(pids)) >= n })
	return runnersIn(pids)
}

func noOverlap(t *testing.T, overlaps string) {
	t.Helper()
	if body, err := os.ReadFile(overlaps); err == nil {
		t.Fatalf("a runner started while these still ran: %s", strings.Fields(string(body)))
	}
}

func setGrace(t *testing.T, grace time.Duration) {
	t.Helper()
	previous := terminateGrace
	terminateGrace = grace
	t.Cleanup(func() { terminateGrace = previous })
}

// Catches a reload, or a core taking over from one that has shut down, starting
// a runner on a conversation that a runner deaf to SIGTERM still writes.
func TestNoRunnerStartsWhileAnEarlierOneStillWrites(t *testing.T) {
	setGrace(t, 200*time.Millisecond)
	argv, pids, overlaps := deafRunner(t)
	opts, boot := testOptions(t)
	boot.argv = argv
	first := testWorkbench(t, newFakeClient(), opts)
	startWorkbench(t, first, opts)
	run := func(c *Core, n int) {
		t.Helper()
		if err := startTerm(c.Term, shownSession(t, c.Sessions).terminal, 80, 24); err != nil {
			t.Fatal(err)
		}
		awaitRunners(t, pids, n)
		noOverlap(t, overlaps)
	}
	run(first, 1)
	if err := first.Sessions.Reload("octopus"); err != nil {
		t.Fatal(err)
	}
	run(first, 2)
	first.Shutdown()
	second := testWorkbench(t, newFakeClient(), opts)
	startWorkbench(t, second, opts)
	run(second, 3)
}

// Catches a session starting over a runner whose supervisor died without it, as
// after the daemon was killed.
func TestARunnerThatOutlivedItsSupervisorKeepsItsSessionClosed(t *testing.T) {
	setGrace(t, 200*time.Millisecond)
	argv, pids, _ := deafRunner(t)
	opts, boot := testOptions(t)
	boot.argv = argv
	c := testWorkbench(t, newFakeClient(), opts)
	startWorkbench(t, c, opts)
	state := shownSession(t, c.Sessions)
	if err := startTerm(c.Term, state.terminal, 80, 24); err != nil {
		t.Fatal(err)
	}
	runner := awaitRunners(t, pids, 1)[0]
	if err := syscall.Kill(ptyPid(state.process), syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the supervisor to die", state.process.Done)

	sessions := t.TempDir()
	other, _, _ := testSessions(t, sessions, boot)
	other.boot.root = func(string) string { return opts.SessionRoot }
	if err := other.Show("octopus"); err == nil {
		t.Fatal("a second runner was started beside the first")
	}
	if err := syscall.Kill(runner, syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the session to be free", func() bool { return other.Show("octopus") == nil })
}

// Catches a window or a new daemon starting a session that waits to reopen, one
// failure holding up the rest, and a session reopened without its conversation.
func TestSessionsWaitingToReopenStartOnceAndByThemselves(t *testing.T) {
	opts, boot := testOptions(t)
	opts.SessionRoot = ""
	kraken := sessionDir(t, opts.Root, "kraken")
	c := testWorkbench(t, newFakeClient(), opts)
	startWorkbench(t, c, opts)
	gone := make(chan struct{})
	if err := c.Reopen([]string{"missing", "kraken"}, func(ctx context.Context) error {
		select {
		case <-gone:
			return nil
		case <-ctx.Done():
			return ctx.Err()
		}
	}); err != nil {
		t.Fatal(err)
	}
	for what, start := range map[string]func() error{
		"show":   func() error { return c.Sessions.Show("kraken") },
		"reload": func() error { return c.Sessions.Reload("kraken") },
		"open":   func() error { return c.OpenSession(kraken, true) },
	} {
		if err := start(); !errors.Is(err, ErrReopening) {
			t.Errorf("%s of a waiting session = %v", what, err)
		}
	}
	replaced := func(func() (string, string)) error { t.Error("it was replaced"); return nil }
	if agents, _ := boot.counts(); agents != 0 || !c.Working() || !errors.Is(c.Replace(StopWork, replaced), ErrHostBusy) {
		t.Fatalf("while sessions wait: %d agents started, working %v", agents, c.Working())
	}
	if waiting, _ := c.Reopened(); !waiting {
		t.Fatal("nothing is said to wait")
	}
	close(gone)
	waitFor(t, "every session to be tried", func() bool { waiting, _ := c.Reopened(); return !waiting })
	if _, failed := c.Reopened(); len(failed) != 1 || !strings.HasPrefix(failed[0], "missing: ") {
		t.Fatalf("not reopened: %q", failed)
	}
	if agents, _ := boot.counts(); agents != 1 || !boot.resumed(t, kraken) || !c.Sessions.BySlug("kraken").alive() || c.Sessions.Current() != nil {
		t.Fatalf("%d agents started, resumed %v, shown %v", agents, boot.resumed(t, kraken), c.Sessions.Current())
	}
}

// Catches sessions started although the daemon that ran them has not gone.
func TestNothingReopensWhileTheOldDaemonStays(t *testing.T) {
	opts, boot := testOptions(t)
	c := testWorkbench(t, newFakeClient(), opts)
	stays := errors.New("still here")
	if err := c.Reopen([]string{"octopus"}, func(context.Context) error { return stays }); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the session to be tried", func() bool { waiting, _ := c.Reopened(); return !waiting })
	if _, failed := c.Reopened(); len(failed) != 1 || !strings.Contains(failed[0], stays.Error()) {
		t.Fatalf("not reopened: %q", failed)
	}
	if agents, _ := boot.counts(); agents != 0 {
		t.Fatal("an agent started")
	}
}

// Catches a restart that ends a session still being made, and agents stopped
// before there is a successor, by the restart or by a reload that meets it.
func TestReplacingABusyCoreStopsNothingItself(t *testing.T) {
	opts, _ := testOptions(t)
	c := testWorkbench(t, newFakeClient(), opts)
	startWorkbench(t, c, opts)
	state := shownSession(t, c.Sessions)
	if err := startTerm(c.Term, state.terminal, 80, 24); err != nil {
		t.Fatal(err)
	}
	made, err := c.Assembly.starts.track()
	if err != nil {
		t.Fatal(err)
	}
	err = c.Replace(StopWork, func(func() (string, string)) error { return nil })
	made()
	if !errors.Is(err, ErrHostBusy) {
		t.Fatalf("a restart during a session start = %v", err)
	}
	failed := errors.New("no successor")
	err = c.Replace(StopWork, func(func() (string, string)) error {
		if live := c.Sessions.Live(); len(live) != 1 || live[0] != "octopus" {
			t.Errorf("live sessions = %q", live)
		}
		if err := c.Sessions.Reload("octopus"); !errors.Is(err, ErrShuttingDown) {
			t.Errorf("a reload during the restart = %v", err)
		}
		return failed
	})
	if !errors.Is(err, failed) || c.Sessions.BySlug("octopus") != state || !state.alive() {
		t.Fatalf("a restart with no successor = %v and left the agent alive %v", err, state.alive())
	}
	if err := c.Sessions.Reload("octopus"); err != nil {
		t.Fatalf("admission stayed shut: %v", err)
	}
}
