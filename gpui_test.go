//go:build !headless

package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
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
	if out, err := exec.CommandContext(t.Context(), bin, "--desktop", "gpui").CombinedOutput(); err == nil || !strings.Contains(string(out), errGPUIMissing.Error()) {
		t.Fatalf("with no companion = %q, %v", out, err)
	}
	if err := os.Symlink("/bin/true", filepath.Join(in.sockets, gpuiName)); err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct{ arg, want string }{
		{"--attach", "flag provided but not defined: -attach"},
		{"octopus", errGPUIUnsupported.Error()},
		{`--workbench-spec={"host":"forge"}`, errGPUIUnsupported.Error()},
		{"", errGPUIBinary.Error()},
	} {
		args := []string{"--desktop", "gpui"}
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
	stub := filepath.Join(in.sockets, gpuiName)
	script := `#!/bin/sh
[ "$#" = 4 ] && [ "$3" = --start ] && [ -f "${1%/*}/$2" ] || exit 3
printf '%s %s\n' "$1" "$2" >> "$0.calls"
printf 1 > "${1%/*}/$2"
`
	if err := os.WriteFile(stub, []byte(script), 0700); err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 2)
	for range 2 {
		go func() { done <- exec.CommandContext(t.Context(), bin, "--desktop", "gpui").Run() }()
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
[ "$#" = 4 ] && [ "$3" = --start ] || exit 4
printf 1 > "${1%/*}/$2"
`
	if err := os.WriteFile(filepath.Join(in.sockets, gpuiName), []byte(script), 0700); err != nil {
		t.Fatal(err)
	}
	run := func(extra ...string) {
		t.Helper()
		args := append([]string{"--desktop", "gpui"}, extra...)
		if out, err := exec.CommandContext(t.Context(), bin, args...).CombinedOutput(); err != nil {
			t.Fatalf("%v: %s (%v)", args, out, err)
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
	stub := filepath.Join(in.sockets, gpuiName)
	run := func(args ...string) (string, error) {
		out, err := exec.CommandContext(t.Context(), bin, args...).CombinedOutput()
		return string(out), err
	}
	start := func() (string, error) { return run("--desktop", "gpui") }
	if out, err := run("--gpui-endpoint"); err == nil || !strings.Contains(out, errGPUIAbsent.Error()) {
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
[ "$#" = 4 ] && [ "$3" = --start ] || exit 4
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
		if got, err := run("--gpui-endpoint"); err != nil || got != want {
			t.Fatalf("resolver got %q, %v, want %s", got, err, want)
		}
	}
	open(first.GRPC)
	if in.pid(t) != pid {
		t.Fatal("a second launch replaced a compatible daemon")
	}
	if out, err := run("--desktop", "gpui", "--runner", "claude"); err == nil || !strings.Contains(out, unknownRunnerFlag) {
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

// wailsOpened is the spec of each Wails window that this install opened.
func (in *install) wailsOpened(t *testing.T) (opened []launch.WorkbenchSpec) {
	t.Helper()
	body, _ := os.ReadFile(in.wails)
	for line := range strings.Lines(string(body)) {
		spec, err := launch.ParseWorkbenchSpec(line)
		if err != nil {
			t.Fatal(err)
		}
		opened = append(opened, spec)
	}
	return opened
}

func (in *install) companion(t *testing.T, script string) string {
	t.Helper()
	stub := filepath.Join(in.sockets, gpuiName)
	if err := os.WriteFile(stub, []byte("#!/bin/sh\nready=${1%/*}/$2\n"+script+"\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	return stub
}

// Catches a GPUI failure that leaves an icon launch with no window, a refusal that
// opens a second desktop on the same refusal, a second daemon or ticket, and a
// named desktop that opens the other one.
func TestGPUIByDefaultFallsBackToWailsOnlyWhereWailsCouldWork(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	run := func(args ...string) (string, error) {
		out, err := exec.CommandContext(t.Context(), bin, args...).CombinedOutput()
		return string(out), err
	}
	var daemon int
	for _, tc := range []struct {
		name, script string
		wails        bool
		says         string
	}{
		{"cannot draw", `printf 'cannot draw: no GPU' > "$ready"; exit 1`, true, "no GPU"},
		{"cannot draw, then hangs", `echo $$ > "$0.pid"; printf 'cannot draw: no GPU' > "$ready"; exec sleep 60`, true, "no GPU"},
		{"crash", "exit 3", true, launch.ErrWorkbenchExited.Error()},
		{"cannot run", "", true, syscall.ENOEXEC.Error()},
		{"untrusted", "", true, errGPUIBinary.Error()},
		{"missing", "", true, ""},
		{"refused by the daemon", `printf 'failed: another release' > "$ready"; exit 1`, false, "another release"},
		{"opens", `printf 1 > "$ready"`, false, ""},
	} {
		t.Run(tc.name, func(t *testing.T) {
			stub := in.companion(t, tc.script)
			switch tc.name {
			case "cannot run":
				// With no user manager the launcher runs the window itself, not systemd-run.
				t.Setenv("XDG_RUNTIME_DIR", "")
				t.Setenv("DBUS_SESSION_BUS_ADDRESS", "")
				if err := os.WriteFile(stub, []byte("\x7fELF"), 0o700); err != nil {
					t.Fatal(err)
				}
			case "untrusted":
				if err := os.Chmod(stub, 0o777); err != nil {
					t.Fatal(err)
				}
			case "missing":
				if err := os.Remove(stub); err != nil {
					t.Fatal(err)
				}
			}
			if err := os.RemoveAll(in.wails); err != nil {
				t.Fatal(err)
			}
			var args []string
			if daemon == 0 {
				args = []string{"--ticket=https://linear.app/acme/issue/T-1"}
			}
			out, err := run(args...)
			opened := in.wailsOpened(t)
			if (err == nil) != (tc.wails || tc.name == "opens") || (len(opened) == 1) != tc.wails {
				t.Fatalf("launch = %q, %v, and Wails got %+v", out, err, opened)
			}
			switch {
			case !tc.wails:
				if !strings.Contains(out, tc.says) {
					t.Fatalf("the launch said %q", out)
				}
			case opened[0].Daemon || opened[0].Ticket != "" || opened[0].Socket != workbench.Discover().Socket:
				t.Fatalf("Wails was to open %+v", opened[0])
			case tc.says == "":
				if len(opened[0].Notices) != 0 {
					t.Fatalf("Wails alerts %q", opened[0].Notices)
				}
			default:
				if notices := opened[0].Notices; len(notices) != 1 || !strings.Contains(notices[0], tc.says) || !strings.Contains(notices[0], "--desktop gpui") {
					t.Fatalf("Wails says %q", notices)
				}
			}
			if daemon == 0 {
				daemon = in.pid(t)
				offer, err := v1.NewAssemblyServiceClient(in.window(t, workbench.Discover().Socket)).Pending(t.Context(), &v1.AssemblyServicePendingRequest{})
				if err != nil || offer.GetTicket() == "" {
					t.Fatalf("offered %v, %v", offer, err)
				}
			}
			if out, err = run("--desktop", "gpui"); (err == nil) != (tc.name == "opens") || !strings.Contains(out, tc.says) || len(in.wailsOpened(t)) != len(opened) {
				t.Fatalf("--desktop gpui = %q, %v", out, err)
			}
			if body, err := os.ReadFile(stub + ".pid"); err == nil {
				pid, _ := strconv.Atoi(strings.TrimSpace(string(body)))
				eventually(t, "the hung window to end", func() bool { return gone(pid) })
			}
			if in.pid(t) != daemon {
				t.Fatal("another daemon started")
			}
		})
	}
}

// Catches Wails opening with no daemon to join, no fallback from a window that never
// answers, and a reason lost when Wails fails too.
func TestGPUIFallbackKeepsEachReason(t *testing.T) {
	in := newInstall(t)
	spec := launch.WorkbenchSpec{Socket: in.start(t)}
	slow := fmt.Errorf("%w: see the log", launch.ErrWorkbenchNotReady)
	if err := fallBack(in.ports.bin, spec, os.Environ(), errGPUIAbsent); !errors.Is(err, errGPUIAbsent) || len(in.wailsOpened(t)) != 0 {
		t.Fatalf("with no published daemon = %v", err)
	}
	if err := fallBack(in.ports.bin, spec, os.Environ(), slow); err != nil {
		t.Fatal(err)
	}
	if opened := in.wailsOpened(t); len(opened) != 1 || len(opened[0].Notices) != 1 || !strings.Contains(opened[0].Notices[0], slow.Error()) {
		t.Fatalf("after a window that never answered, Wails got %+v", opened)
	}
	if err := os.WriteFile(in.wails+".dies", nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := fallBack(in.ports.bin, spec, os.Environ(), slow); !errors.Is(err, launch.ErrWorkbenchNotReady) || !errors.Is(err, launch.ErrWorkbenchExited) {
		t.Fatalf("with both desktops failing = %v", err)
	}
}

// Catches a terminal launch whose reason nobody sees, or that the window repeats.
func TestGPUIFallbackTellsATerminalAndNotTheWindow(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	stub := in.companion(t, `printf 'cannot draw: no GPU' > "$ready"; exit 1`)
	says := func(want string) {
		t.Helper()
		user := startTyping(t, exec.CommandContext(t.Context(), bin))
		user.sees(t, want)
		<-user.ended
	}
	says("no GPU")
	if err := os.Remove(stub); err != nil {
		t.Fatal(err)
	}
	says(gpuiMissingNotice)
	if opened := in.wailsOpened(t); len(opened) != 2 || slices.ContainsFunc(opened, func(s launch.WorkbenchSpec) bool { return len(s.Notices) != 0 }) {
		t.Fatalf("Wails got %+v", opened)
	}
}

// Catches a launch that names no desktop opening Wails where GPUI works, and
// --desktop wails opening GPUI.
func TestGPUIOpensUnlessWailsIsNamed(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	stub := in.companion(t, `echo >> "$0.ran"; printf 1 > "$ready"`)
	for i, tc := range []struct {
		args        []string
		gpui, wails int
	}{
		{nil, 1, 0},
		{[]string{"--ticket=https://linear.app/acme/issue/T-1"}, 2, 0},
		{[]string{"--linear-issue=T-1"}, 3, 0},
		{[]string{"--desktop", "wails"}, 3, 1},
	} {
		out, err := exec.CommandContext(t.Context(), bin, tc.args...).CombinedOutput()
		ran, _ := os.ReadFile(stub + ".ran")
		if err != nil || len(ran) != tc.gpui || len(in.wailsOpened(t)) != tc.wails {
			t.Fatalf("launch %d, %q = %q, %v, after %d GPUI and %d Wails windows", i, tc.args, out, err, len(ran), len(in.wailsOpened(t)))
		}
	}
	if help := helpFor(t); !strings.Contains(help, `(default: "gpui")`) {
		t.Fatalf("help names no default:\n%s", help)
	}
}

// Catches a picker that offers a forgotten host again, or a list that differs from
// the one Wails reads.
func TestInternalHostsListsAndForgetsWhatWailsReads(t *testing.T) {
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
		t.Fatalf("after forgetting forge: %q, then %q, and Wails reads %q", got, hosts(), config.RecentHosts())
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
	if err := os.WriteFile(filepath.Join(f.sockets, gpuiName), []byte("#!/bin/sh\n"+script+"\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	return f, bin
}

// Catches --host quietly ignored, which would open this machine's sessions, and a
// launch that signs in for itself.
func TestGPUIHostIsRefusedRatherThanIgnored(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	stub := filepath.Join(in.sockets, gpuiName)
	if err := os.WriteFile(stub, []byte("#!/bin/sh\necho opened > \"$0.opened\"\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", t.TempDir())
	for _, tc := range []struct {
		args []string
		want string
	}{
		{[]string{"--host", "forge"}, errGPUIHost.Error()},
		{[]string{"--desktop", "wails", "--host", "forge"}, errGPUIHost.Error()},
		{[]string{"--desktop", "gpui", "--host", "forge", "octopus"}, errGPUIHost.Error()},
		{[]string{"--desktop", "gpui", "--host", "forge", "--ticket", "https://linear.app/acme/issue/T-1"}, errGPUIHost.Error()},
		{[]string{"--desktop", "gpui", "--host", ""}, remote.ErrNoHost.Error()},
		{[]string{"--desktop", "gpui", "--host=-oProxyCommand=true"}, remote.ErrNoHost.Error()},
		{[]string{"--desktop", "gpui", "--host", "forge"}, "qrouton connect forge"},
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
	f, bin := remoteLauncher(t, `[ "$#" = 6 ] && [ "$3 $5 $6" = "--start --host forge" ] || exit 4
printf '%s' "$1" > "$0.endpoint"
if [ -f "$0.refuse" ]; then printf 'failed: forge said no' > "${1%/*}/$2"; exit 1; fi
printf 1 > "${1%/*}/$2"`)
	stub := filepath.Join(f.sockets, gpuiName)
	socket := f.connect(t, farHost).socket(t)
	signedIn := len(f.pids("sshs"))
	open := func() (string, error) {
		out, err := exec.CommandContext(t.Context(), bin, "--desktop", "gpui", "--host", farHost).CombinedOutput()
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
	pidFile := filepath.Join(in.sockets, gpuiName+".pid")
	opening := run(t, exec.Command(bin, append([]string{"--desktop", "gpui"}, args...)...))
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
	if err := os.WriteFile(filepath.Join(in.sockets, gpuiName), []byte("#!/bin/sh\n"+sleepingWindow+"\n"), 0o700); err != nil {
		t.Fatal(err)
	}
	in.interrupts(t, bin, syscall.SIGTERM)
	if workbench.Discover().GRPC == "" {
		t.Error("the daemon went with the window")
	}
}

// Catches a restart whose new window opens elsewhere or without its notice, and a
// flag that is quietly ignored.
func TestGPUIOpensOnTheSessionAndNoticeItIsGiven(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	stub := in.companion(t, `printf '%s\n' "$@" > "$0.args"; printf 1 > "$ready"`)
	for _, args := range [][]string{{"--session", "octopus"}, {"--notice", "late"}, {"--desktop", "wails", "--session", "octopus"}} {
		if out, err := exec.CommandContext(t.Context(), bin, args...).CombinedOutput(); err == nil || !strings.Contains(string(out), errGPUISession.Error()) {
			t.Fatalf("%v = %q, %v", args, out, err)
		}
	}
	if d := workbench.Discover(); d.Socket != "" {
		t.Fatal("a daemon started here")
	}
	for _, tc := range []struct{ args, want []string }{
		{[]string{"--session=octopus", "--notice=Couldn’t reopen squid."}, []string{"--start", "Couldn’t reopen squid.", "--session", "octopus"}},
		{nil, []string{"--start", ""}},
	} {
		if out, err := exec.CommandContext(t.Context(), bin, append([]string{"--desktop", "gpui"}, tc.args...)...).CombinedOutput(); err != nil {
			t.Fatalf("%v: %s (%v)", tc.args, out, err)
		}
		said, err := os.ReadFile(stub + ".args")
		if got := strings.Split(strings.TrimSuffix(string(said), "\n"), "\n"); err != nil || len(got) < 2 || !slices.Equal(got[2:], tc.want) {
			t.Fatalf("%v gave the window %q, %v", tc.args, got, err)
		}
	}
}
