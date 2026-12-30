package core

import (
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
