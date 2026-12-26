//go:build !windows

package main

import (
	"bufio"
	"bytes"
	"errors"
	"fmt"
	"io/fs"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// host is an install with a login shell and a user manager of its own, so no
// check looks at this machine's.
type host struct {
	*install
	// manager is where the fake systemd-run and loginctl live, first on PATH.
	manager  string
	shellEnv string
}

func newHost(t *testing.T) *host {
	t.Helper()
	h := &host{install: newInstall(t), manager: t.TempDir(), shellEnv: filepath.Join(t.TempDir(), "env")}
	t.Setenv("PATH", h.manager+":"+os.Getenv("PATH"))
	h.tool(t, "systemd-run", `while [ "$1" != -- ]; do shift; done; shift; exec "$@"`)
	h.tool(t, "loginctl", "echo yes")
	h.loginShell(t, "exit 0")
	return h
}

func (h *host) tool(t *testing.T, name, body string) string {
	t.Helper()
	path := filepath.Join(h.manager, name)
	if err := os.WriteFile(path, []byte("#!/bin/sh\n"+body+"\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	return path
}

func (h *host) loginShell(t *testing.T, body string) {
	t.Helper()
	t.Setenv("SHELL", h.tool(t, "login-shell", "env > "+h.shellEnv+"\necho \"$@\" >> "+h.shellEnv+"\n"+body))
}

func (h *host) run(args ...string) (string, error) {
	var out bytes.Buffer
	app := commandLine()
	app.Writer = &out
	err := app.Run(append([]string{appName, possessName}, args...))
	return out.String(), err
}

func windowsLogged(t *testing.T, h *host) []string {
	t.Helper()
	found, err := filepath.Glob(filepath.Join(filepath.Dir(h.descriptor()), "*.window.log"))
	if err != nil {
		t.Fatal(err)
	}
	return found
}

// Catches a check that lets a daemon be reached or started on a machine it
// would be no use on, and one that names no way to fix it.
func TestPossessRefusesOnAnyFailedCheck(t *testing.T) {
	for name, tc := range map[string]struct {
		spoil     func(t *testing.T, h *host)
		fix       string
		linuxOnly bool
	}{
		"socket directory": {fix: "chmod 700 ", spoil: func(t *testing.T, h *host) {
			if err := os.Chmod(h.sockets, 0o770); err != nil {
				t.Fatal(err)
			}
		}},
		"config": {fix: "config.json", spoil: func(t *testing.T, _ *host) {
			if err := os.WriteFile(config.Path(), []byte("{"), 0o644); err != nil {
				t.Fatal(err)
			}
		}},
		"sessions root": {fix: "config.json", spoil: danglingRoot},
		"linger":        {fix: userscope.EnableLingerCmd, linuxOnly: true, spoil: func(t *testing.T, h *host) { h.tool(t, "loginctl", "echo no") }},
		"path":          {fix: linkTarget, spoil: func(t *testing.T, h *host) { h.loginShell(t, "exit 1") }},
		"a login shell that never ends": {fix: loginShellTry, spoil: func(t *testing.T, h *host) {
			previous := loginShellWait
			loginShellWait = 200 * time.Millisecond
			t.Cleanup(func() { loginShellWait = previous })
			h.loginShell(t, "sleep 60 & wait")
		}},
	} {
		t.Run(name, func(t *testing.T) {
			if tc.linuxOnly && !userscope.Supported {
				t.Skip("no user manager here")
			}
			h := newHost(t)
			received := eavesdrop(t)
			tc.spoil(t, h)
			found := possessFaults()
			if len(found) != 1 || found[0].Problem == "" || !strings.Contains(found[0].Fix, tc.fix) {
				t.Fatalf("found %+v, want one fault fixed by %q", found, tc.fix)
			}
			if _, err := h.run(); !errors.Is(err, errNotPossessed) {
				t.Fatalf("possess = %v", err)
			}
			sentNothing(t, received)
		})
	}
}

// danglingRoot is a sessions folder that looks absent and cannot be made.
func danglingRoot(t *testing.T, h *host) {
	t.Helper()
	link := filepath.Join(h.root, "dangling")
	if err := os.Symlink(filepath.Join(h.root, "nowhere"), link); err != nil {
		t.Fatal(err)
	}
	t.Setenv("QROUTON_ROOT", link)
}

// Catches possess failing a check only after the running daemon has taken up
// this terminal's environment.
func TestPossessKeepsTheDaemonsEnvironmentWhenACheckFails(t *testing.T) {
	h := newHost(t)
	socket := h.start(t)
	t.Setenv("QR_WHO", "second")
	danglingRoot(t, h)
	if _, err := h.run(); !errors.Is(err, errNotPossessed) {
		t.Errorf("possess = %v", err)
	}
	h.runAgent(t, h.window(t, socket))
	if env := launchedEnv(t, h.records, 0); slices.Contains(env, "QR_WHO=second") {
		t.Error("the daemon took up the environment of a possess that failed")
	}
}

// Catches a login shell that never ends leaving its children behind.
func TestPossessEndsEverythingASlowLoginShellStarted(t *testing.T) {
	h := newHost(t)
	previous := loginShellWait
	loginShellWait = time.Second
	t.Cleanup(func() { loginShellWait = previous })
	started := filepath.Join(t.TempDir(), "pid")
	h.loginShell(t, "sleep 60 & echo $! > "+started+"; wait")
	if found := loginPathFault(); found == nil {
		t.Fatal("a login shell that never ends passed")
	}
	body, err := os.ReadFile(started)
	if err != nil {
		t.Fatal(err)
	}
	pid, err := strconv.Atoi(strings.TrimSpace(string(body)))
	if err != nil {
		t.Fatal(err)
	}
	eventually(t, "the shell's child to end", func() bool { return gone(pid) })
}

// Catches a window that missed the news starting the daemon the user has just
// stopped, or refusing to once the user has started another.
func TestStopKeepsAWindowThatMissedItFromStartingADaemon(t *testing.T) {
	h := newHost(t)
	h.start(t)
	if _, err := h.run(possessStopName); err != nil {
		t.Fatal(err)
	}
	if _, err := h.ports.Revive(t.Context()); !errors.Is(err, api.ErrWorkbenchStopped) {
		t.Fatalf("a window reviving after a stop = %v", err)
	}
	if _, err := h.run(); err != nil {
		t.Fatal(err)
	}
	h.signal(t, syscall.SIGKILL)
	eventually(t, "the daemon to die", func() bool { _, ok := h.ports.Find(); return !ok })
	h.start(t)
}

// Catches the PATH check asking a shell that already has this terminal's PATH.
func TestPossessAsksALoginShellAsBareAsOneOverSSH(t *testing.T) {
	h := newHost(t)
	t.Setenv("QR_WHO", "this terminal")
	if found := loginPathFault(); found != nil {
		t.Fatal(found)
	}
	asked, err := os.ReadFile(h.shellEnv)
	if err != nil {
		t.Fatal(err)
	}
	// A failure names no value, since an environment holds credentials.
	lines := strings.Split(string(asked), "\n")
	for _, want := range []string{"PATH=" + systemPath, "HOME=" + os.Getenv("HOME"), "-l -c " + loginProbe} {
		if !slices.Contains(lines, want) {
			t.Errorf("the login shell was not given %q", want)
		}
	}
	if strings.Contains(string(asked), "QR_WHO") {
		t.Error("the login shell was given this terminal's environment")
	}
}

// Catches possess opening a window, starting a second daemon, or leaving later
// agents on the environment of the terminal before.
func TestPossessLeavesOneDaemonOnTheNewestEnvironment(t *testing.T) {
	h := newHost(t)
	t.Setenv("QR_WHO", "first")
	if out, err := h.run(); err != nil || !strings.Contains(out, ".log") {
		t.Fatalf("possess = %q, %v", out, err)
	}
	first, ok := h.ports.Find()
	if !ok {
		t.Fatal("possess returned before its daemon was published")
	}
	t.Setenv("QR_WHO", "second")
	if _, err := h.run(); err != nil {
		t.Fatal(err)
	}
	if again, ok := h.ports.Find(); !ok || again != first {
		t.Fatalf("a second possess moved the daemon from %s to %s", first, again)
	}
	if count, err := daemonWindows(workbench.GRPCPath(first)); err != nil || count != 0 {
		t.Fatalf("%d windows are attached, %v", count, err)
	}
	if logs := windowsLogged(t, h); len(logs) != 0 {
		t.Fatalf("possess opened windows logging to %v", logs)
	}
	h.runAgent(t, h.window(t, first))
	if env := launchedEnv(t, h.records, 0); !slices.Contains(env, "QR_WHO=second") {
		t.Fatal("an agent started afterwards runs in the first terminal's environment")
	}
}

// watching attaches as a window does and answers how its stream ends.
func (h *host) watching(t *testing.T, socket string) <-chan error {
	t.Helper()
	raw, err := api.DialUnix(workbench.GRPCPath(socket))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = raw.Close() })
	hello, err := qroutonv1.NewWorkbenchServiceClient(raw).Hello(t.Context(), &qroutonv1.HelloRequest{
		Protocol: api.ProtocolVersion, Capabilities: []string{string(core.CapabilityWindow)}})
	if err != nil {
		t.Fatal(err)
	}
	stream, err := qroutonv1.NewEventServiceClient(api.Identified(raw, hello.GetClientId())).Subscribe(t.Context(), &qroutonv1.SubscribeRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := stream.Header(); err != nil {
		t.Fatal(err)
	}
	ended := make(chan error, 1)
	go func() {
		for {
			if _, err := stream.Recv(); err != nil {
				ended <- api.FromStatus(err)
				return
			}
		}
	}()
	return ended
}

// Catches a stop that ends work nobody said to end, one that returns with the
// daemon or its agent still there, and a window left to guess why it went.
func TestStopRefusesWhileAnAgentRunsUnlessForced(t *testing.T) {
	h := newHost(t)
	socket := h.start(t)
	h.runAgent(t, h.window(t, socket))
	agent := agentPID(t)
	if _, err := h.run(possessStopName); !errors.Is(err, errStopBusy) {
		t.Fatalf("stopping over a running agent = %v", err)
	}
	if found, ok := h.ports.Find(); !ok || found != socket || gone(agent) {
		t.Fatalf("a refused stop left %s, %v, agent gone %v", found, ok, gone(agent))
	}
	ended := h.watching(t, socket)
	out, err := h.run(possessStopName, "--"+forceFlag)
	if err != nil || !strings.Contains(out, stoppedText) || !strings.Contains(out, "windows still open: ") {
		t.Fatalf("a forced stop = %q, %v", out, err)
	}
	if !gone(agent) || workbench.Answered(socket) {
		t.Fatalf("stop returned with the agent gone %v, the socket answering %v", gone(agent), workbench.Answered(socket))
	}
	if err := <-ended; !errors.Is(err, api.ErrWorkbenchStopped) {
		t.Fatalf("the window's stream ended with %v", err)
	}
}

// Catches an idle daemon that will not stop, a second stop that fails, and a
// daemon that cannot start where one has stopped.
func TestStopEndsAnIdleDaemonAndLeavesRoomForTheNext(t *testing.T) {
	h := newHost(t)
	first := h.start(t)
	ended := h.watching(t, first)
	if _, err := h.run(possessStopName); err != nil {
		t.Fatal(err)
	}
	if err := <-ended; !errors.Is(err, api.ErrWorkbenchStopped) {
		t.Fatalf("the window's stream ended with %v", err)
	}
	if out, err := h.run(possessStopName); err != nil || !strings.Contains(out, nothingToStop) {
		t.Fatalf("stopping nothing = %q, %v", out, err)
	}
	if _, err := h.run(); err != nil {
		t.Fatal(err)
	}
	if next, ok := h.ports.Find(); !ok || next == first {
		t.Fatalf("possess after a stop left %s, %v", next, ok)
	}
}

// Catches an upgrade that leaves the user with "unknown workbench operation".
func TestStopSaysHowToReplaceADaemonTooOldToStop(t *testing.T) {
	h := newHost(t)
	serveOldDaemon(t)
	if _, err := h.run(possessStopName); !errors.Is(err, errTooOldToStop) || !strings.Contains(err.Error(), "qrouton possess") {
		t.Fatalf("stopping an old daemon = %v", err)
	}
}

// serveOldDaemon publishes a daemon from before stop was an operation.
func serveOldDaemon(t *testing.T) {
	t.Helper()
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{socket, workbench.GRPCPath(socket)} {
		listener, err := net.Listen("unix", path)
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { _ = listener.Close() })
		go func() {
			for {
				conn, err := listener.Accept()
				if err != nil {
					return
				}
				go func() {
					defer conn.Close()
					if _, err := bufio.NewReader(conn).ReadBytes('\n'); err == nil {
						_, _ = conn.Write([]byte(`{"error":"unknown workbench operation \"stop\""}` + "\n"))
					}
				}()
			}
		}()
	}
	if err := workbench.Publish(socket); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { workbench.Unpublish(socket) })
}

// everything is the path, mode, change time and content of all that is under roots.
func everything(t *testing.T, roots ...string) string {
	t.Helper()
	var out strings.Builder
	for _, root := range roots {
		err := filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
			if errors.Is(err, fs.ErrNotExist) {
				return nil
			}
			if err != nil {
				return err
			}
			info, err := entry.Info()
			if err != nil {
				return err
			}
			var body []byte
			if info.Mode().IsRegular() && !strings.HasSuffix(path, ".log") {
				body, err = os.ReadFile(path)
			}
			fmt.Fprintln(&out, path, info.Mode(), info.ModTime(), string(body))
			return err
		})
		if err != nil {
			t.Fatal(err)
		}
	}
	return out.String()
}

// Catches a status that makes, closes or tidies anything where no daemon runs,
// or that says so with an exit code of 0.
func TestPossessStatusChangesNothingWithNoDaemon(t *testing.T) {
	stale := func(t *testing.T, h *host) {
		h.start(t)
		h.signal(t, syscall.SIGKILL)
		eventually(t, "the daemon to die", func() bool { d, err := workbench.Look(); return err == nil && d.Socket == "" })
	}
	for name, tc := range map[string]struct {
		lay  func(t *testing.T, h *host)
		want string
	}{
		"nothing there yet": {want: daemonAbsent, lay: func(t *testing.T, h *host) {
			root := filepath.Join(h.sockets, "later")
			previous := workbench.SetSocketRootForTest(root)
			t.Cleanup(func() { workbench.SetSocketRootForTest(previous) })
			t.Setenv("QROUTON_ROOT", filepath.Join(h.root, "later"))
		}},
		"a directory to be closed": {want: daemonAbsent, lay: func(t *testing.T, h *host) {
			if err := os.Chmod(h.sockets, 0o755); err != nil {
				t.Fatal(err)
			}
		}},
		"a directory not to be trusted": {want: daemonUnreadable, lay: func(t *testing.T, h *host) {
			if err := os.Chmod(h.sockets, 0o770); err != nil {
				t.Fatal(err)
			}
		}},
		"a dead daemon's files": {want: daemonAbsent, lay: stale},
		"a daemon on its way out": {want: daemonLegacy, lay: func(t *testing.T, _ *host) {
			socket, err := workbench.NewSocketPath()
			if err != nil {
				t.Fatal(err)
			}
			listener, err := net.Listen("unix", socket)
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { _ = listener.Close() })
			if err := workbench.Publish(socket); err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { workbench.Unpublish(socket) })
		}},
	} {
		t.Run(name, func(t *testing.T) {
			h := newHost(t)
			tc.lay(t, h)
			roots := []string{h.sockets, h.root, os.Getenv("XDG_CONFIG_HOME"), os.Getenv("XDG_CACHE_HOME")}
			before := everything(t, roots...)
			out, err := h.run(possessStatusName)
			if !errors.Is(err, errNoDaemon) || !strings.HasPrefix(out, tc.want+"\n") {
				t.Fatalf("status = %q, %v", out, err)
			}
			if after := everything(t, roots...); after != before {
				t.Fatalf("status changed\n%s\nto\n%s", before, after)
			}
		})
	}
}

// Catches a status that refreshes, replaces or stops the daemon it describes,
// one that gets its facts wrong, and a failed check that changes its exit code.
func TestPossessStatusDescribesARunningDaemonAndLeavesItAlone(t *testing.T) {
	h := newHost(t)
	socket := h.start(t)
	roots := []string{h.sockets, h.root, os.Getenv("XDG_CONFIG_HOME"), os.Getenv("XDG_CACHE_HOME")}
	before := everything(t, roots...)
	t.Setenv("QR_WHO", "second")
	previous := version
	t.Cleanup(func() { version = previous })
	expect := func(wants ...string) {
		t.Helper()
		out, err := h.run(possessStatusName)
		if err != nil {
			t.Fatal(err)
		}
		for _, want := range append(wants, daemonRunning) {
			if !strings.Contains(out, want) {
				t.Errorf("status = %q, want %q", out, want)
			}
		}
	}
	own := api.Build("")
	expect(fmt.Sprintf(sameBuildFormat, own), fmt.Sprintf(windowsAndWorkFormat, 0, workIdle), checksPassed)
	version = "newer"
	expect(fmt.Sprintf(otherBuildFormat, own, "newer"))
	h.loginShell(t, "exit 1")
	expect("cannot find qrouton", linkTarget)
	if after := everything(t, roots...); after != before {
		t.Fatalf("status changed\n%s\nto\n%s", before, after)
	}
	h.runAgent(t, h.window(t, socket))
	if env := launchedEnv(t, h.records, 0); slices.Contains(env, "QR_WHO=second") {
		t.Fatal("status gave the daemon this terminal's environment")
	}
	expect(fmt.Sprintf(windowsAndWorkFormat, 1, workRunning))
}

// Catches a status that fails, or guesses, at a daemon too old to be asked.
func TestPossessStatusSaysWhatItCanOfAnOlderDaemon(t *testing.T) {
	h := newHost(t)
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	cfg := &config.Config{Root: h.root, Welcomed: true}
	served, err := api.Start(core.Options{Root: cfg.Root, Config: cfg, Launcher: workbenchPorts{cfg: cfg}}, socket, "older")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(served.Close)
	if err := errors.Join(served.ServeUnix(workbench.GRPCPath(socket)), workbench.Publish(socket)); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { workbench.Unpublish(socket) })
	h.window(t, socket)
	out, err := h.run(possessStatusName)
	if err != nil || !strings.Contains(out, "build: older, but") || !strings.Contains(out, fmt.Sprintf(windowsAndWorkFormat, 1, workUnknown)) {
		t.Fatalf("status = %q, %v", out, err)
	}
}
