package shellenv

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/service"
	"github.com/kieranajp/qrouton/internal/workbench"
)

const secret = "do-not-log-me"

// account has a shell of its own, whose startup files are the script it is given.
// $answer runs the command that qrouton asked for.
type account struct {
	dir, sockets, runs string
	logged             *bytes.Buffer
}

func newAccount(t *testing.T, startup string) *account {
	t.Helper()
	sockets, err := os.MkdirTemp("/tmp", "qrs-")
	if err != nil {
		t.Fatal(err)
	}
	previous := workbench.SetSocketRootForTest(filepath.Join(sockets, "s"))
	a := &account{dir: t.TempDir(), sockets: sockets, logged: &bytes.Buffer{}}
	a.runs = filepath.Join(a.dir, "runs")
	log.SetOutput(a.logged)
	t.Cleanup(func() {
		log.SetOutput(os.Stderr)
		workbench.SetSocketRootForTest(previous)
		_ = os.RemoveAll(sockets)
	})
	t.Setenv("HOME", t.TempDir())
	t.Setenv("QR_HELPER", filepath.Join(sockets, "s"))
	t.Setenv("QR_SECRET", secret)
	t.Setenv(FakeAccountsEnvVar, a.dir)
	a.write(t, "shell", fmt.Sprintf("echo \"$*\" >> %q\nfor answer; do :; done\n%s", a.runs, startup))
	a.names(t, filepath.Join(a.dir, "shell"))
	return a
}

func (a *account) write(t *testing.T, name, body string) {
	t.Helper()
	if err := os.WriteFile(filepath.Join(a.dir, name), []byte("#!/bin/sh\n"+body+"\n"), 0o755); err != nil {
		t.Fatal(err)
	}
}

func (a *account) names(t *testing.T, shell string) {
	t.Helper()
	a.write(t, getentName, fmt.Sprintf("[ \"$1 $2\" = 'passwd %d' ] && echo 'me:x:%d:100:Me, at home:/home/me:%s'", os.Getuid(), os.Getuid(), shell))
}

func (a *account) resolve(t *testing.T) ([]string, error) {
	t.Helper()
	bin, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	return Resolve(t.Context(), "'"+bin+"'")
}

// asked is the flags of each run of the shell.
func (a *account) asked() (flags []string) {
	body, _ := os.ReadFile(a.runs)
	for line := range strings.Lines(string(body)) {
		before, _, _ := strings.Cut(line, " '")
		flags = append(flags, before)
	}
	return flags
}

func (a *account) leftSockets(t *testing.T) []string {
	t.Helper()
	left, err := filepath.Glob(filepath.Join(a.sockets, "s", "*", "*"+socketSuffix))
	if err != nil {
		t.Fatal(err)
	}
	return left
}

func hurry(t *testing.T, limit time.Duration) {
	t.Helper()
	prevAttempt, prevDelivery := attemptWait, deliveryWait
	attemptWait = limit
	if deliveryWait > limit/4 {
		deliveryWait = limit / 4
	}
	t.Cleanup(func() {
		attemptWait = prevAttempt
		deliveryWait = prevDelivery
	})
}

// Catches an environment spoilt by what startup files print, one without what
// they set, and one that describes the shell or the daemon's unit.
func TestTheShellsOwnEnvironmentIsUsed(t *testing.T) {
	a := newAccount(t, `echo "QR_NOISE=stdout"; echo noise >&2
export QR_ADDED="two
lines" PATH="/from/profile:$PATH" SHLVL=4 PWD=/elsewhere
eval "$answer"
echo more; exit 7`)
	t.Setenv("SHELL", "/bin/left-over")
	t.Setenv("TERM", "")
	_ = os.Unsetenv("TERM")
	for _, name := range systemdVars {
		t.Setenv(name, "unit")
	}
	env, err := a.resolve(t)
	if err != nil {
		t.Fatal(err)
	}
	for name, want := range map[string]string{"QR_ADDED": "two\nlines", "QR_SECRET": secret, "SHELL": filepath.Join(a.dir, "shell")} {
		if got, _ := environ.Lookup(env, name); got != want {
			t.Errorf("%s = %q", name, got)
		}
	}
	if path, _ := environ.Lookup(env, "PATH"); !strings.HasPrefix(path, "/from/profile:") {
		t.Error("the PATH is not the shell's")
	}
	for _, name := range slices.Concat(systemdVars, shellVars, []string{"TERM", "QR_NOISE"}) {
		if _, found := environ.Lookup(env, name); found {
			t.Errorf("%s was passed on", name)
		}
	}
	if asked := a.asked(); !slices.Equal(asked, []string{"-i -l -c"}) {
		t.Errorf("the shell was run with %q", asked)
	}
	if left := a.leftSockets(t); len(left) != 0 || a.logged.Len() != 0 {
		t.Errorf("left %d sockets, and logged %d bytes", len(left), a.logged.Len())
	}
}

// Catches the start of a shell's environment that is not systemd's own, and an
// account whose HOME systemd does not name.
func TestTheShellStartsFromSystemdsEnvironment(t *testing.T) {
	if !service.Supported {
		t.Skip("no systemd here")
	}
	a := newAccount(t, `eval "$answer"`)
	t.Setenv("QR_STALE", "from the daemon")
	systemdEnv := map[string]string{
		"SSH_AUTH_SOCK": "/run/agent",
		"QR_HELPER":     filepath.Join(a.sockets, "s"),
		"INVOCATION_ID": "x",
	}
	if gorace := os.Getenv("GORACE"); gorace != "" {
		systemdEnv["GORACE"] = gorace
	}
	envJSON, err := json.Marshal(systemdEnv)
	if err != nil {
		t.Fatal(err)
	}
	a.write(t, "systemctl", fmt.Sprintf("[ \"$*\" = '--user show-environment --output=json' ] || exit 1\ncat <<'EOF'\n%s\nEOF", envJSON))
	t.Setenv(service.FakeSystemctlEnvVar, filepath.Join(a.dir, "systemctl"))
	env, err := a.resolve(t)
	if err != nil {
		t.Fatal(err)
	}
	for name, want := range map[string]string{"SSH_AUTH_SOCK": "/run/agent", "HOME": os.Getenv("HOME"), "QR_STALE": "", "INVOCATION_ID": ""} {
		if got, _ := environ.Lookup(env, name); got != want {
			t.Errorf("%s = %q, want %q", name, got, want)
		}
	}
}

// Catches a shell that only works without its interactive files, or only as an
// interactive one, being given up on, and a failure that says too much or too little.
func TestEachWayOfRunningTheShellIsTried(t *testing.T) {
	for name, tc := range map[string]struct {
		startup string
		asked   []string
		fails   bool
		says    string
	}{
		"interactive files that fail": {startup: `[ "$1" = -i ] && exit 9; eval "$answer"`, asked: []string{"-i -l -c", "-l -c"}, says: "exit status 9"},
		"files that end the shell":    {startup: `exit 0`, asked: []string{"-i -l -c", "-l -c"}, fails: true, says: ErrNoAnswer.Error()},
		"interactive files that hang": {startup: `[ "$1" = -i ] && sleep 60; eval "$answer"`, asked: []string{"-i -l -c", "-l -c"}, says: "deadline"},
	} {
		t.Run(name, func(t *testing.T) {
			hurry(t, 400*time.Millisecond)
			a := newAccount(t, tc.startup)
			env, err := a.resolve(t)
			if (err != nil) != tc.fails {
				t.Fatalf("resolving = %v", err)
			}
			if got, _ := environ.Lookup(env, "QR_SECRET"); got != secret {
				t.Error("the answer lacks what the shell was given")
			}
			if asked := a.asked(); !slices.Equal(asked, tc.asked) {
				t.Errorf("the shell was run with %q", asked)
			}
			logged := a.logged.String()
			if !strings.Contains(logged, filepath.Join(a.dir, "shell")) || !strings.Contains(logged, tc.says) || strings.Contains(logged, fallbackLogText) != tc.fails {
				t.Errorf("logged %q", logged)
			}
			if strings.Contains(logged, secret) || strings.Contains(logged, "QR_") {
				t.Error("the log holds part of the environment")
			}
			if left := a.leftSockets(t); len(left) != 0 {
				t.Errorf("left %q", left)
			}
		})
	}
}

// Catches a hung shell that outlives its time limit, or whose children do when
// it gave them a process group of their own.
func TestAHungShellIsEndedWithItsChildren(t *testing.T) {
	if _, err := os.Stat(processes); err != nil {
		t.Skip("no list of processes here")
	}
	hurry(t, 400*time.Millisecond)
	a := newAccount(t, "")
	pids := filepath.Join(a.dir, "pids")
	a.write(t, "shell", fmt.Sprintf("set -m\necho $$ >> %[1]q\nsleep 60 &\necho $! >> %[1]q\nwait", pids))
	began := time.Now()
	if _, err := a.resolve(t); !errors.Is(err, context.DeadlineExceeded) || time.Since(began) > 5*time.Second {
		t.Fatalf("a hung shell = %v after %v", err, time.Since(began))
	}
	body, _ := os.ReadFile(pids)
	started := strings.Fields(string(body))
	if len(started) != 4 {
		t.Fatalf("the shell started %q", started)
	}
	for _, field := range started {
		pid, _ := strconv.Atoi(field)
		for deadline := time.Now().Add(10 * time.Second); !errors.Is(syscall.Kill(pid, 0), syscall.ESRCH); time.Sleep(10 * time.Millisecond) {
			if time.Now().After(deadline) {
				t.Fatalf("process %d of %q is still running", pid, started)
			}
		}
	}
}

// Catches what startup files leave in the background piling up with each start of
// an agent.
func TestNothingAShellLeavesBehindOutlivesItsAnswer(t *testing.T) {
	pidFile := filepath.Join(t.TempDir(), "pid")
	a := newAccount(t, fmt.Sprintf("sleep 60 &\necho $! > %q\neval \"$answer\"", pidFile))
	if _, err := a.resolve(t); err != nil {
		t.Fatal(err)
	}
	body, _ := os.ReadFile(pidFile)
	pid, err := strconv.Atoi(strings.TrimSpace(string(body)))
	if err != nil {
		t.Fatal(err)
	}
	for deadline := time.Now().Add(10 * time.Second); !errors.Is(syscall.Kill(pid, 0), syscall.ESRCH); time.Sleep(10 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatal("the background job is still running")
		}
	}
}

// Catches a slow account database using up the time of the way that would work.
func TestASlowSearchLeavesTimeForEachWay(t *testing.T) {
	hurry(t, 700*time.Millisecond)
	a := newAccount(t, `[ "$1" = -i ] && sleep 60; eval "$answer"`)
	a.write(t, getentName, fmt.Sprintf("sleep 0.7; echo 'me:x:%d:1::/:%s'", os.Getuid(), filepath.Join(a.dir, "shell")))
	began := time.Now()
	if _, err := a.resolve(t); err != nil || time.Since(began) > 3*time.Second {
		t.Fatalf("resolving = %v after %v", err, time.Since(began))
	}
}

// Catches a shell that has answered holding things up as it leaves.
func TestAShellThatLingersAfterAnsweringIsNotWaitedOut(t *testing.T) {
	a := newAccount(t, "eval \"$answer\"\nsleep 60")
	began := time.Now()
	if _, err := a.resolve(t); err != nil || time.Since(began) > 5*time.Second {
		t.Fatalf("resolving = %v after %v", err, time.Since(began))
	}
}

// Catches the lookup of the account's shell trusting SHELL, stopping at a getent
// that is missing, or running something that is not a path.
func TestTheAccountsShellIsLookedUp(t *testing.T) {
	a := newAccount(t, "")
	line := func(shell string) string {
		return fmt.Sprintf("other:x:1:1::/:/bin/no\nme:x:%d:1::/home/me:%s\n", os.Getuid(), shell)
	}
	for name, tc := range map[string]struct{ getent, passwd, want string }{
		"getent":            {getent: "/bin/one", passwd: "/bin/two", want: "/bin/one"},
		"no getent":         {passwd: "/bin/two", want: "/bin/two"},
		"nobody":            {},
		"not a path":        {getent: "zsh", passwd: "bash"},
		"an account's gaps": {getent: " ", want: fallback},
	} {
		t.Run(name, func(t *testing.T) {
			_ = os.Remove(filepath.Join(a.dir, getentName))
			_ = os.Remove(filepath.Join(a.dir, getentTable))
			if tc.getent != "" {
				a.names(t, strings.TrimSpace(tc.getent))
			}
			if tc.passwd != "" {
				if err := os.WriteFile(filepath.Join(a.dir, getentTable), []byte(line(tc.passwd)), 0o644); err != nil {
					t.Fatal(err)
				}
			}
			if got, err := loginShell(t.Context()); got != tc.want || (err != nil) != (tc.want == "") {
				t.Fatalf("the shell is %q, %v", got, err)
			}
		})
	}
}

// Catches a socket open to others, one that takes part of an answer or a second
// one, and one left behind by a daemon that was killed.
func TestTheSocketTakesOneWholeAnswer(t *testing.T) {
	a := newAccount(t, "")
	dir, err := workbench.SocketDirectory()
	if err != nil {
		t.Fatal(err)
	}
	stale := filepath.Join(dir, "stale"+socketSuffix)
	old, err := net.ListenUnix("unix", &net.UnixAddr{Name: stale, Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	old.SetUnlinkOnClose(false)
	_ = old.Close()

	listener, answers, err := listen()
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	path := listener.Addr().String()
	if left := a.leftSockets(t); !slices.Equal(left, []string{path}) {
		t.Fatalf("the sockets are %q", left)
	}
	for at, want := range map[string]os.FileMode{path: 0o600, dir: 0o700} {
		if info, err := os.Lstat(at); err != nil || info.Mode().Perm() != want {
			t.Fatalf("%s has mode %v, %v", at, info.Mode().Perm(), err)
		}
	}
	if d, err := workbench.Look(); err != nil || d.Legacy {
		t.Fatalf("a launcher would take the socket for an old qrouton: %+v, %v", d, err)
	}
	for _, part := range []string{"", "QR_PART=1\x00", "QR_PART=1"} {
		conn, err := net.Dial("unix", path)
		if err != nil {
			t.Fatal(err)
		}
		_, _ = conn.Write([]byte(part))
		_ = conn.Close()
	}
	t.Setenv("QR_WHO", "whole")
	if err := Send(path); err != nil {
		t.Fatal(err)
	}
	if env := <-answers; !slices.Contains(env, "QR_WHO=whole") {
		t.Fatal("part of an answer was taken")
	}
	for deadline := time.Now().Add(10 * time.Second); len(a.leftSockets(t)) != 0; time.Sleep(time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatal("the socket is still there after its answer")
		}
	}
	if err := Send(path); err == nil {
		t.Fatal("a second answer was taken")
	}
}

// Catches the environment sent to a socket that somebody else put forward.
func TestSendRefusesASocketOutsideThePrivateFolder(t *testing.T) {
	a := newAccount(t, "")
	path := filepath.Join(a.sockets, "elsewhere"+socketSuffix)
	listener, err := net.Listen("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	if err := Send(path); !errors.Is(err, ErrNotOurs) {
		t.Fatalf("sending elsewhere = %v", err)
	}
}

// Catches a test that would run the shell of whoever runs it.
func TestAnUnfakedAccountPanics(t *testing.T) {
	t.Setenv(FakeAccountsEnvVar, "")
	defer func() {
		if recover() == nil {
			t.Fatal("the user's own shell was looked up")
		}
	}()
	_, _ = loginShell(t.Context())
}
