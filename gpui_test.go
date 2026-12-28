//go:build !headless

package main

import (
	"errors"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"

	v1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/remote"
	"github.com/kieranajp/qrouton/internal/workbench"
)

const unknownRunnerFlag = "flag provided but not defined: -runner"

func (in *install) gpuiLauncher(t *testing.T) string {
	t.Helper()
	bin := filepath.Join(in.sockets, "qrouton")
	body, err := os.ReadFile(in.ports.bin)
	if err != nil {
		t.Fatal(err)
	}
	if err = os.WriteFile(bin, body, 0o700); err != nil {
		t.Fatal(err)
	}
	return bin
}

func TestGPUIRejectsRemovedFlagAndUntrustedCompanionBeforeStartup(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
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

// Catches a window that opens after the user has given up on it.
func TestInterruptingAGPUIHostLaunchEndsItsWindow(t *testing.T) {
	f, bin := remoteLauncher(t, `echo $$ > "$0.pid"; exec sleep 60`)
	f.connect(t, farHost).socket(t)
	pidFile := filepath.Join(f.sockets, gpuiName+".pid")
	launch := run(t, exec.Command(bin, "--desktop", "gpui", "--host", farHost))
	var pid int
	eventually(t, "the window to start", func() bool {
		body, _ := os.ReadFile(pidFile)
		pid, _ = strconv.Atoi(strings.TrimSpace(string(body)))
		return pid != 0
	})
	if err := launch.cmd.Process.Signal(syscall.SIGINT); err != nil {
		t.Fatal(err)
	}
	launch.exits(t, 1)
	if said := launch.err.String(); said != "" {
		t.Fatalf("the launch ended by itself, saying %q", said)
	}
	eventually(t, "the window to end", func() bool { return gone(pid) })
}
