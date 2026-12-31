package main

import (
	"encoding/json"
	"errors"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"

	hostscmd "github.com/kieranajp/qrouton/cmd/hosts"
	v1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/remote"
	"github.com/kieranajp/qrouton/internal/workbench"
)

const unknownRunnerFlag = "flag provided but not defined: -runner"

func (in *install) gpuiLauncher(t *testing.T) string {
	t.Helper()
	return in.launcherIn(t, in.sockets)
}

func (in *install) launcherIn(t *testing.T, dir string) string {
	t.Helper()
	bin := filepath.Join(dir, "qrouton")
	_ = os.Remove(bin)
	if err := os.Link(in.ports.bin, bin); err == nil {
		return bin
	}
	src, err := os.Open(in.ports.bin)
	if err != nil {
		t.Fatal(err)
	}
	defer src.Close()
	staged, err := os.CreateTemp(dir, "qrouton-*")
	if err != nil {
		t.Fatal(err)
	}
	defer os.Remove(staged.Name())
	_, err = io.Copy(staged, src)
	if err := errors.Join(err, staged.Chmod(0o700), staged.Close()); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(staged.Name(), bin); err != nil {
		t.Fatal(err)
	}
	return bin
}

// Catches an odd argument or companion that gets as far as starting a daemon.
func TestGPUIRejectsRemovedFlagAndUntrustedCompanionBeforeStartup(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	if out, err := exec.CommandContext(t.Context(), bin).CombinedOutput(); err == nil || !strings.Contains(string(out), errWindowMissing.Error()) {
		t.Fatalf("with no companion = %q, %v", out, err)
	}
	if err := os.Symlink("/bin/true", filepath.Join(in.sockets, windowName)); err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct{ arg, want string }{
		{"--attach", "flag provided but not defined: -attach"},
		{"octopus", errUnknownCommand.Error()},
		{`--workbench-spec={"host":"forge","socket":"/tmp/x.sock"}`, errOldWindow.Error()},
		{"", errWindowBinary.Error()},
	} {
		var args []string
		if tc.arg != "" {
			args = append(args, tc.arg)
		}
		if out, err := exec.CommandContext(t.Context(), bin, args...).CombinedOutput(); err == nil || !strings.Contains(string(out), tc.want) {
			t.Fatalf("%v = %q, %v, want %q", args, out, err, tc.want)
		}
	}
	if d := workbench.Discover(); d.Socket != "" || d.Legacy {
		t.Fatal("started a daemon")
	}
}

func TestGPUIConcurrentWindowsShareOneDaemonWithSeparateReadinessFiles(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	stub := filepath.Join(in.sockets, windowName)
	script := `#!/bin/sh
[ "$#" = 6 ] && [ "$3 $5" = "--start --launcher" ] && [ -f "${1%/*}/$2" ] || exit 3
printf '%s %s\n' "$1" "$2" >> "$0.calls"
printf 1 > "${1%/*}/$2"
`
	if err := os.WriteFile(stub, []byte(script), 0700); err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 2)
	for range 2 {
		go func() { done <- exec.CommandContext(t.Context(), bin).Run() }()
	}
	for range 2 {
		if err := <-done; err != nil {
			t.Error(err)
		}
	}
	calls, err := os.ReadFile(stub + ".calls")
	fields := strings.Fields(string(calls))
	endpoint := workbench.Discover().GRPC
	if err != nil || len(fields) != 4 || fields[0] != endpoint || fields[2] != endpoint || fields[1] == fields[3] {
		t.Fatalf("window calls %q, endpoint %q: %v", calls, endpoint, err)
	}
}

func TestGPUIEndpointRejectsLinkedDirectoriesAndSockets(t *testing.T) {
	in := newInstall(t)
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	dir := filepath.Dir(socket)
	real := dir + ".real"
	if err = os.Rename(dir, real); err != nil {
		t.Fatal(err)
	}
	if err = os.Symlink(real, dir); err != nil {
		t.Fatal(err)
	}
	if err = workbench.ValidateSocketDirectory(); !errors.Is(err, workbench.ErrUnsafeSocket) {
		t.Fatalf("linked socket directory: %v", err)
	}
	if err = os.Remove(dir); err != nil {
		t.Fatal(err)
	}
	if err = os.Rename(real, dir); err != nil {
		t.Fatal(err)
	}
	sock, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	defer sock.Close()
	path := workbench.GRPCPath(socket)
	if err = os.Symlink(socket, path); err != nil {
		t.Fatal(err)
	}
	d := workbench.Discovery{Socket: socket, GRPC: path}
	if err = d.ValidateSockets(); !errors.Is(err, workbench.ErrUnsafeSocket) {
		t.Fatalf("accepted linked endpoint in %s: %v", in.sockets, err)
	}
}

func TestGPUIFirstRunAndTicketsReuseOneDaemonAndOnePendingOffer(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	root := t.TempDir()
	in.save(t, &config.Config{Root: root})
	script := `#!/bin/sh
[ "$#" = 6 ] && [ "$3 $5" = "--start --launcher" ] || exit 4
printf 1 > "${1%/*}/$2"
`
	if err := os.WriteFile(filepath.Join(in.sockets, windowName), []byte(script), 0700); err != nil {
		t.Fatal(err)
	}
	run := func(extra ...string) {
		t.Helper()
		if out, err := exec.CommandContext(t.Context(), bin, extra...).CombinedOutput(); err != nil {
			t.Fatalf("%v: %s (%v)", extra, out, err)
		}
	}
	run()
	d := workbench.Discover()
	conn := in.window(t, d.Socket)
	state, err := v1.NewEventServiceClient(conn).Snapshot(t.Context(), &v1.EventServiceSnapshotRequest{})
	if err != nil || !state.GetChrome().GetWelcoming() {
		t.Fatalf("missing welcome: %v", err)
	}
	run("--ticket=https://linear.app/acme/issue/T-1")
	run("--linear-issue=T-1")
	offer, err := v1.NewAssemblyServiceClient(conn).Pending(t.Context(), &v1.AssemblyServicePendingRequest{})
	if err != nil || offer.GetTicket() != "https://linear.app/issue/T-1" || workbench.Discover().Socket != d.Socket {
		t.Fatalf("ticket %v, %v", offer, err)
	}
}

func TestGPUIWindowFailureReusesTheDaemonAndResolverFollowsOnlyPublishedReplacements(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	stub := filepath.Join(in.sockets, windowName)
	run := func(args ...string) (string, error) {
		out, err := exec.CommandContext(t.Context(), bin, args...).CombinedOutput()
		return string(out), err
	}
	start := func() (string, error) { return run() }
	if out, err := run("--" + windowEndpointFlag); err == nil || !strings.Contains(out, errWindowAbsent.Error()) {
		t.Fatalf("cold lookup = %q, %v", out, err)
	}
	if err := os.WriteFile(stub, []byte("#!/bin/sh\necho failed >&2\nexit 3\n"), 0700); err != nil {
		t.Fatal(err)
	}
	if out, err := start(); err == nil || !strings.Contains(out, "log") {
		t.Fatalf("failed window: %q, %v", out, err)
	}
	first := workbench.Discover()
	pid := in.pid(t)
	if first.GRPC == "" {
		t.Fatal("failed window took the daemon with it")
	}
	script := `#!/bin/sh
[ "$#" = 6 ] && [ "$3 $5" = "--start --launcher" ] || exit 4
printf '%s\n' "$1" > "$0.endpoint"
printf 1 > "${1%/*}/$2"
`
	if err := os.WriteFile(stub, []byte(script), 0700); err != nil {
		t.Fatal(err)
	}
	open := func(want string) {
		t.Helper()
		if out, err := start(); err != nil {
			t.Fatalf("open: %q, %v", out, err)
		}
		if got, err := os.ReadFile(stub + ".endpoint"); err != nil || string(got) != want+"\n" {
			t.Fatalf("window got %q, %v, want %s", got, err, want)
		}
		if got, err := run("--" + windowEndpointFlag); err != nil || got != want {
			t.Fatalf("resolver got %q, %v, want %s", got, err, want)
		}
	}
	open(first.GRPC)
	if in.pid(t) != pid {
		t.Fatal("a second launch replaced a compatible daemon")
	}
	if out, err := run("--runner", "claude"); err == nil || !strings.Contains(out, unknownRunnerFlag) {
		t.Fatalf("runner override = %q, %v", out, err)
	}
	if answer := in.present(t, first.Socket, "newer"); !answer.Replaced {
		t.Fatal("idle daemon refused handover")
	}
	next := workbench.Discover()
	if next.Socket == first.Socket || next.GRPC == "" {
		t.Fatal("no successor")
	}
	open(next.GRPC)
	in.runAgent(t, in.window(t, next.Socket))
	launchedEnv(t, in.records, 0)
	if answer := in.present(t, next.Socket, "newer"); answer.Replaced {
		t.Fatal("replaced a busy daemon")
	}
	open(next.GRPC)
}

func (in *install) companion(t *testing.T, script string) string {
	t.Helper()
	stub := filepath.Join(in.sockets, windowName)
	if err := os.WriteFile(stub, []byte("#!/bin/sh\nready=${1%/*}/$2\n"+script+"\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	return stub
}

// Catches a failed launch that says nothing or exits as if it had worked, leaves a
// daemon that no window asked for, or starts a second one when it is tried again.
func TestAFailedLaunchSaysWhyAndExitsWithAnError(t *testing.T) {
	const cannotDraw = `printf 'cannot draw: no GPU' > "$ready"; `
	for _, tc := range []struct {
		name, script string
		lay          func(t *testing.T, in *install, stub string)
		says         []string
		daemon       bool
	}{
		{name: "missing", says: []string{errWindowMissing.Error(), "qrouton possess"}, lay: func(t *testing.T, _ *install, stub string) {
			if err := os.Remove(stub); err != nil {
				t.Fatal(err)
			}
		}},
		{name: "untrusted", says: []string{errWindowBinary.Error()}, lay: func(t *testing.T, _ *install, stub string) {
			if err := os.Chmod(stub, 0o777); err != nil {
				t.Fatal(err)
			}
		}},
		{name: "no display", says: []string{errNoDisplay.Error()}, lay: func(t *testing.T, _ *install, _ string) {
			if runtime.GOOS != "linux" {
				t.Skip("only Linux names its display in the environment")
			}
			t.Setenv("WAYLAND_DISPLAY", "")
			t.Setenv("XDG_RUNTIME_DIR", t.TempDir())
		}},
		{name: "no graphics driver", script: cannotDraw + "exit 1", says: []string{launch.ErrCannotDraw.Error(), "no GPU"}, daemon: true},
		{name: "hangs after its reason", script: `echo $$ > "$0.pid"; ` + cannotDraw + "exec sleep 60", says: []string{"no GPU"}, daemon: true},
		{name: "crash", script: "echo boom >&2; exit 3", says: []string{launch.ErrWorkbenchExited.Error(), "exit status 3", ".window.log"}, daemon: true},
		{name: "built for another machine", says: []string{syscall.ENOEXEC.Error()}, daemon: true, lay: func(t *testing.T, _ *install, stub string) {
			// With no user manager the launcher runs the window itself, not systemd-run.
			t.Setenv("XDG_RUNTIME_DIR", "")
			t.Setenv("DBUS_SESSION_BUS_ADDRESS", "")
			if err := os.WriteFile(stub, []byte("\x7fELF"), 0o700); err != nil {
				t.Fatal(err)
			}
		}},
		{name: "daemon cannot start", says: []string{"config.json", "unexpected end of JSON input"}, lay: func(t *testing.T, _ *install, _ string) {
			if err := os.WriteFile(config.Path(), []byte("{"), 0o600); err != nil {
				t.Fatal(err)
			}
		}},
		{name: "daemon too old", says: []string{errWorkbenchRunning.Error()}, lay: func(t *testing.T, _ *install, _ string) {
			socket, err := workbench.NewSocketPath()
			if err != nil {
				t.Fatal(err)
			}
			old, err := net.Listen("unix", socket)
			if err != nil {
				t.Fatal(err)
			}
			t.Cleanup(func() { old.Close() })
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			in := newInstall(t)
			bin := in.gpuiLauncher(t)
			stub := in.companion(t, tc.script)
			if tc.lay != nil {
				tc.lay(t, in, stub)
			}
			var first int
			for range 2 {
				out, err := exec.CommandContext(t.Context(), bin).CombinedOutput()
				var exit *exec.ExitError
				if !errors.As(err, &exit) || exit.ExitCode() != 1 {
					t.Fatalf("launch = %q, %v, want exit code 1", out, err)
				}
				for _, want := range tc.says {
					if !strings.Contains(string(out), want) {
						t.Fatalf("the launch said %q, want %q", out, want)
					}
				}
				if _, up := daemonSocket(); up != tc.daemon {
					t.Fatalf("a daemon was left running: %v", up)
				}
				if !tc.daemon {
					continue
				}
				if pid := in.pid(t); first == 0 {
					first = pid
				} else if pid != first {
					t.Fatal("a second daemon started")
				}
			}
			if body, err := os.ReadFile(stub + ".pid"); err == nil {
				pid, _ := strconv.Atoi(strings.TrimSpace(string(body)))
				eventually(t, "the hung window to end", func() bool { return gone(pid) })
			}
		})
	}
}

// Catches a window from an older release that asks for another one and hears
// nothing, or is given one that it cannot run.
func TestAnOldWindowIsToldToCloseAndRunQroutonAgain(t *testing.T) {
	in := newInstall(t)
	spec := launch.WorkbenchSpec{Host: "forge", Ready: "window-1", Socket: filepath.Join(in.sockets, "ab.sock")}
	answer := filepath.Join(in.sockets, spec.Ready)
	if err := os.WriteFile(answer, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	out, err := exec.CommandContext(t.Context(), in.ports.bin, "--"+workbenchSpecFlag, spec.Marshal()).CombinedOutput()
	if err == nil || !strings.Contains(string(out), errOldWindow.Error()) {
		t.Fatalf("an old window's request = %q, %v", out, err)
	}
	if said, err := os.ReadFile(answer); err != nil || string(said) != "failed: "+errOldWindow.Error() {
		t.Fatalf("the old window was told %q, %v", said, err)
	}
}

// Catches a picker that offers a forgotten host again, or a list that differs from
// the one that is saved.
func TestInternalHostsListsAndForgetsWhatIsSaved(t *testing.T) {
	in := newInstall(t)
	hosts := func(args ...string) (listed []string) {
		t.Helper()
		out, err := exec.CommandContext(t.Context(), in.ports.bin, append([]string{launch.InternalCommand, hostscmd.Command.Name}, args...)...).Output()
		if err := errors.Join(err, json.Unmarshal(out, &listed)); err != nil {
			t.Fatalf("%q, %v", out, err)
		}
		return listed
	}
	if got := hosts(); got == nil || len(got) != 0 {
		t.Fatalf("a new install lists %#v", got)
	}
	for _, host := range []string{"studio", "forge"} {
		if err := config.RememberHost(host); err != nil {
			t.Fatal(err)
		}
	}
	if got := hosts(); !slices.Equal(got, []string{"forge", "studio"}) {
		t.Fatalf("listed %q", got)
	}
	want := []string{"studio"}
	if got := hosts("--forget=forge"); !slices.Equal(got, want) || !slices.Equal(hosts(), want) || !slices.Equal(config.RecentHosts(), want) {
		t.Fatalf("after forgetting forge: %q, then %q, and saved %q", got, hosts(), config.RecentHosts())
	}
}

// remoteLauncher is a qrouton whose companion is this script, and a link to a far
// daemon held by a connect of its own.
func remoteLauncher(t *testing.T, script string) (connector, string) {
	t.Helper()
	needsSession(t)
	f := newConnector(t)
	f.start(t)
	bin := f.gpuiLauncher(t)
	if err := os.WriteFile(filepath.Join(f.sockets, windowName), []byte("#!/bin/sh\n"+script+"\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	return f, bin
}

// Catches --host quietly ignored, which would open this machine's sessions, and a
// launch that signs in for itself.
func TestGPUIHostIsRefusedRatherThanIgnored(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	stub := filepath.Join(in.sockets, windowName)
	if err := os.WriteFile(stub, []byte("#!/bin/sh\necho opened > \"$0.opened\"\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", t.TempDir())
	for _, tc := range []struct {
		args []string
		want string
	}{
		{[]string{"--host", "forge", "octopus"}, errWindowHost.Error()},
		{[]string{"--host", "forge", "--ticket", "https://linear.app/acme/issue/T-1"}, errWindowHost.Error()},
		{[]string{"--host", ""}, remote.ErrNoHost.Error()},
		{[]string{"--host=-oProxyCommand=true"}, remote.ErrNoHost.Error()},
		{[]string{"--host", "forge"}, "qrouton connect forge"},
	} {
		if out, err := exec.CommandContext(t.Context(), bin, tc.args...).CombinedOutput(); err == nil || !strings.Contains(string(out), tc.want) {
			t.Errorf("%v = %q, %v, want %q", tc.args, out, err, tc.want)
		}
	}
	if _, err := os.Stat(stub + ".opened"); err == nil {
		t.Error("a window opened")
	}
	if d := workbench.Discover(); d.Socket != "" || d.Legacy {
		t.Error("a daemon started here")
	}
}

// Catches a window sent to a daemon other than the host's, a failure whose reason
// is lost, and a host remembered although no window opened.
func TestGPUIHostOpensOnTheLinkAndRemembersOnlyAWindowThatOpened(t *testing.T) {
	f, bin := remoteLauncher(t, `[ "$#" = 8 ] && [ "$3 $5 $7 $8" = "--start --launcher --host forge" ] || exit 4
printf '%s' "$1" > "$0.endpoint"
if [ -f "$0.refuse" ]; then printf 'failed: forge said no' > "${1%/*}/$2"; exit 1; fi
printf 1 > "${1%/*}/$2"`)
	stub := filepath.Join(f.sockets, windowName)
	socket := f.connect(t, farHost).socket(t)
	signedIn := len(f.pids("sshs"))
	open := func() (string, error) {
		out, err := exec.CommandContext(t.Context(), bin, "--host", farHost).CombinedOutput()
		return string(out), err
	}
	if err := os.WriteFile(stub+".refuse", nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if out, err := open(); err == nil || !strings.Contains(out, "forge said no") || len(config.RecentHosts()) != 0 {
		t.Fatalf("a failed window = %q, %v, and remembered %v", out, err, config.RecentHosts())
	}
	if err := os.Remove(stub + ".refuse"); err != nil {
		t.Fatal(err)
	}
	if out, err := open(); err != nil || !strings.Contains(out, "on forge") {
		t.Fatalf("open = %q, %v", out, err)
	}
	if got, err := os.ReadFile(stub + ".endpoint"); err != nil || string(got) != socket {
		t.Fatalf("the window got %q, %v, want %q", got, err, socket)
	}
	if got := config.RecentHosts(); !slices.Equal(got, []string{farHost}) {
		t.Fatalf("remembered %v", got)
	}
	if ran := len(f.pids("sshs")) - signedIn; ran != 0 {
		t.Fatalf("the launcher ran ssh %d times", ran)
	}
	f.signal(t, syscall.SIGTERM)
	f.connect(t, "--check", farHost).exits(t, 4)
	if out, err := open(); err == nil || !strings.Contains(out, "qrouton connect forge") {
		t.Fatalf("on a link that is down = %q, %v", out, err)
	}
}

// interrupts ends a launch whose companion sleeps, and expects its window to go too.
func (in *install) interrupts(t *testing.T, bin string, sig syscall.Signal, args ...string) {
	t.Helper()
	pidFile := filepath.Join(in.sockets, windowName+".pid")
	opening := run(t, exec.Command(bin, args...))
	var pid int
	eventually(t, "the window to start", func() bool {
		body, _ := os.ReadFile(pidFile)
		pid, _ = strconv.Atoi(strings.TrimSpace(string(body)))
		return pid != 0
	})
	if err := opening.cmd.Process.Signal(sig); err != nil {
		t.Fatal(err)
	}
	opening.exits(t, 1)
	if said := opening.err.String(); said != "" {
		t.Fatalf("the launch ended by itself, saying %q", said)
	}
	eventually(t, "the window to end", func() bool { return gone(pid) })
	if err := os.Remove(pidFile); err != nil {
		t.Fatal(err)
	}
}

const sleepingWindow = `echo $$ > "$0.pid"; exec sleep 60`

// Catches a window that opens after the user, or the window being left, has given
// up on it.
func TestInterruptingAGPUIHostLaunchEndsItsWindow(t *testing.T) {
	f, bin := remoteLauncher(t, sleepingWindow)
	f.connect(t, farHost).socket(t)
	for _, sig := range []syscall.Signal{syscall.SIGINT, syscall.SIGTERM} {
		f.interrupts(t, bin, sig, "--host", farHost)
	}
}

// Catches the same on the way back to this computer.
func TestInterruptingALocalGPUILaunchEndsItsWindow(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	if err := os.WriteFile(filepath.Join(in.sockets, windowName), []byte("#!/bin/sh\n"+sleepingWindow+"\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	in.interrupts(t, bin, syscall.SIGTERM)
	if workbench.Discover().GRPC == "" {
		t.Error("the daemon went with the window")
	}
}

// Catches a restart whose new window opens elsewhere or without its notice.
func TestGPUIOpensOnTheSessionAndNoticeItIsGiven(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	stub := in.companion(t, `printf '%s\n' "$@" > "$0.args"; printf 1 > "$ready"`)
	launcher, err := filepath.EvalSymlinks(bin)
	if err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct{ args, want []string }{
		{[]string{"--session=octopus", "--notice=Couldn’t reopen squid."}, []string{"--start", "Couldn’t reopen squid.", "--launcher", launcher, "--session", "octopus"}},
		{nil, []string{"--start", "", "--launcher", launcher}},
	} {
		if out, err := exec.CommandContext(t.Context(), bin, tc.args...).CombinedOutput(); err != nil {
			t.Fatalf("%v: %s (%v)", tc.args, out, err)
		}
		said, err := os.ReadFile(stub + ".args")
		if got := strings.Split(strings.TrimSuffix(string(said), "\n"), "\n"); err != nil || len(got) < 2 || !slices.Equal(got[2:], tc.want) {
			t.Fatalf("%v gave the window %q, %v", tc.args, got, err)
		}
	}
}

// Catches a window that is not found off PATH, one that anybody could have replaced,
// and one told to run a launcher that is not where it was installed.
func TestTheWindowIsFoundBesideQroutonOrInLib(t *testing.T) {
	for _, place := range []string{"tools", filepath.Join("lib", appName)} {
		t.Run(place, func(t *testing.T) {
			in := newInstall(t)
			// The folder is not called bin, as a custom BINDIR need not be.
			dir, home := filepath.Join(in.sockets, "tools"), filepath.Join(in.sockets, place)
			if err := errors.Join(os.MkdirAll(dir, 0o755), os.MkdirAll(home, 0o755)); err != nil {
				t.Fatal(err)
			}
			bin, window := in.launcherIn(t, dir), filepath.Join(home, windowName)
			if err := os.WriteFile(window, []byte("#!/bin/sh\nprintf %s \"$6\" > \"$0.launcher\"; printf 1 > \"${1%/*}/$2\"\n"), 0o755); err != nil {
				t.Fatal(err)
			}
			link := filepath.Join(in.sockets, "qr")
			if err := os.Symlink(bin, link); err != nil {
				t.Fatal(err)
			}
			if out, err := exec.CommandContext(t.Context(), link).CombinedOutput(); err != nil {
				t.Fatalf("launch = %q, %v", out, err)
			}
			told, _ := os.ReadFile(window + ".launcher")
			if want, err := filepath.EvalSymlinks(bin); err != nil || string(told) != want {
				t.Fatalf("the window was told to run %q, want %q (%v)", told, want, err)
			}
			if err := os.Chmod(window, 0o777); err != nil {
				t.Fatal(err)
			}
			if out, err := exec.CommandContext(t.Context(), link).CombinedOutput(); err == nil || !strings.Contains(string(out), errWindowBinary.Error()) {
				t.Fatalf("a window anybody can change = %q, %v", out, err)
			}
		})
	}
}
