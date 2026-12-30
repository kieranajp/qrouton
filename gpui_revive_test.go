//go:build !headless

package main

import (
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"

	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// crash kills this install's daemon, once its command line shows that it is this
// install's.
func (in *install) crash(t *testing.T) {
	t.Helper()
	pid := in.pid(t)
	args, err := exec.CommandContext(t.Context(), "ps", "-ww", "-o", "args=", "-p", strconv.Itoa(pid)).Output()
	if err != nil || !strings.Contains(string(args), in.sockets) {
		t.Fatalf("process %d is not this test's daemon: %q, %v", pid, args, err)
	}
	if err := syscall.Kill(pid, syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	eventually(t, "the daemon to die", func() bool { _, ok := in.ports.Find(); return !ok && gone(pid) })
}

func revives(t *testing.T, bin string, env ...string) (endpoint string, err error) {
	t.Helper()
	cmd := exec.CommandContext(t.Context(), bin, "--"+gpuiReviveFlag)
	cmd.Env = append(os.Environ(), env...)
	out, err := cmd.Output()
	return string(out), err
}

// Catches a second daemon beside a live one, when two windows lose theirs at once
// or when one asks although it is still there.
func TestGPUIReviveStartsOneDaemonForTwoWindows(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	first := workbench.GRPCPath(in.start(t))
	pid := in.pid(t)
	if again, err := revives(t, bin); err != nil || again != first || in.pid(t) != pid {
		t.Fatalf("reviving beside a live daemon = %q, %v, want %q", again, err, first)
	}
	in.crash(t)
	type answer struct {
		endpoint string
		err      error
	}
	answers := make(chan answer, 2)
	for range 2 {
		go func() {
			endpoint, err := revives(t, bin)
			answers <- answer{endpoint, err}
		}()
	}
	a, b := <-answers, <-answers
	if a.err != nil || b.err != nil || a.endpoint != b.endpoint || a.endpoint == first || a.endpoint != workbench.Discover().GRPC {
		t.Fatalf("two windows were given %+v and %+v after %s", a, b, first)
	}
}

// Catches a window that undoes the user's stop, and a stop it cannot tell from a crash.
func TestGPUIReviveLeavesAStoppedDaemonDown(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	in.start(t)
	if out, err := exec.CommandContext(t.Context(), bin, "possess", "stop").CombinedOutput(); err != nil {
		t.Fatalf("possess stop = %q, %v", out, err)
	}
	endpoint, err := revives(t, bin)
	var exited *exec.ExitError
	if !errors.As(err, &exited) || exited.ExitCode() != exitDaemonStopped || endpoint != "" {
		t.Fatalf("reviving a stopped daemon = %q, %v", endpoint, err)
	}
	out, err := exec.CommandContext(t.Context(), bin, "--"+gpuiReviveFlag, "octopus").CombinedOutput()
	if err == nil || !strings.Contains(string(out), errGPUIResolve.Error()) {
		t.Fatalf("an odd argument = %q, %v", out, err)
	}
	if d := workbench.Discover(); d.Socket != "" || d.Legacy {
		t.Fatal("a daemon came back")
	}
}

// Catches a menu launch replacing a terminal's PATH once the daemon was revived, and
// the mark that prevents it reaching an agent, or a window no terminal opened.
func TestGPUIReviveKeepsTheTerminalsEnvironment(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	stub := in.companion(t, `env > "$0.env"; printf 1 > "$ready"`)
	const mark = launch.InteractiveEnvVar + "=1"
	windowEnv := func() []string {
		t.Helper()
		body, err := os.ReadFile(stub + ".env")
		if err != nil {
			t.Fatal(err)
		}
		return strings.Split(strings.TrimSpace(string(body)), "\n")
	}
	fromMenu := func(env ...string) {
		t.Helper()
		cmd := exec.CommandContext(t.Context(), bin)
		cmd.Env = append(os.Environ(), env...)
		if out, err := cmd.CombinedOutput(); err != nil {
			t.Fatalf("a menu launch = %q, %v", out, err)
		}
	}

	terminal := "PATH=" + filepath.Join(in.root, "terminal") + ":" + os.Getenv("PATH")
	cmd := exec.CommandContext(t.Context(), bin)
	cmd.Env = append(os.Environ(), terminal)
	user := startTyping(t, cmd)
	user.sees(t, "opened")
	<-user.ended
	env := windowEnv()
	if !slices.Contains(env, mark) || !slices.Contains(env, terminal) {
		t.Fatalf("the terminal's window got %q", env)
	}

	in.crash(t)
	if _, err := revives(t, bin, terminal, mark); err != nil {
		t.Fatal(err)
	}
	fromMenu(mark)
	if env := windowEnv(); slices.Contains(env, mark) {
		t.Error("a window that another window opened passes for a terminal's")
	}
	in.runAgent(t, in.window(t, workbench.Discover().Socket))
	agent := launchedEnv(t, in.records, 0)
	if !slices.Contains(agent, terminal) || slices.Contains(agent, mark) {
		t.Fatalf("the agent got %q", agent)
	}
}
