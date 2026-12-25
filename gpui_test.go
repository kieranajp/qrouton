//go:build !headless

package main

import (
	"context"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/kieranajp/qrouton/internal/api"
	v1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

const unknownRunnerFlag = "flag provided but not defined: -runner"

type attachProbe struct {
	v1.UnimplementedWorkbenchServiceServer
	compatible atomic.Bool
}

func (p *attachProbe) Hello(_ context.Context, req *v1.HelloRequest) (*v1.HelloResponse, error) {
	if !p.compatible.Load() || req.Protocol != api.ProtocolVersion || len(req.Capabilities) != 0 {
		return nil, status.Error(codes.FailedPrecondition, "incompatible daemon")
	}
	return &v1.HelloResponse{Protocol: api.ProtocolVersion, ClientId: "gpui"}, nil
}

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

// Attaching may only probe Hello and launch its own sibling, even under contention.
func TestGPUIAttach(t *testing.T) {
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	t.Setenv("PATH", in.sockets)
	run := func(extra ...string) error {
		args := append([]string{"--desktop", "gpui", "--attach"}, extra...)
		output, err := exec.CommandContext(t.Context(), bin, args...).CombinedOutput()
		if err != nil {
			return fmt.Errorf("%w: %s", err, output)
		}
		return nil
	}
	refuse := func(want error, extra ...string) {
		t.Helper()
		if err := run(extra...); err == nil || !strings.Contains(err.Error(), want.Error()) {
			t.Fatalf("attach %v = %v, want %v", extra, err, want)
		}
	}
	for _, option := range []string{"--ticket=T-1", "--linear-issue=T-1", "octopus", "agent", "internal", "possess"} {
		refuse(errGPUIAttachOptions, option)
	}
	if err := run("--runner=codex"); err == nil || !strings.Contains(err.Error(), unknownRunnerFlag) {
		t.Fatalf("attach accepted the private runner flag or misreported it: %v", err)
	}
	refuse(errGPUIAbsent)
	if d := workbench.Discover(); d.Socket != "" || d.Legacy {
		t.Fatal("started a daemon")
	}
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	listener, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	var launches atomic.Int32
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			if n, _ := conn.Read(make([]byte, 1)); n != 0 {
				launches.Add(1)
			}
			conn.Close()
		}
	}()
	refuse(errGPUILegacy)
	if err = workbench.Publish(socket); err != nil {
		t.Fatal(err)
	}
	defer workbench.Unpublish(socket)
	rpc, err := net.Listen("unix", workbench.GRPCPath(socket))
	if err != nil {
		t.Fatal(err)
	}
	server := grpc.NewServer()
	probe := new(attachProbe)
	v1.RegisterWorkbenchServiceServer(server, probe)
	go server.Serve(rpc)
	defer server.Stop()
	refuse(errGPUIHandshake)
	probe.compatible.Store(true)
	refuse(errGPUIBinary)
	stub := filepath.Join(in.sockets, gpuiName)
	if err = os.Symlink("/bin/true", stub); err != nil {
		t.Fatal(err)
	}
	refuse(errGPUIBinary)
	if err = os.Remove(stub); err != nil {
		t.Fatal(err)
	}
	script := `#!/bin/sh
[ "$#" = 2 ] && [ "$1" = "$EXPECTED" ] && [ -f "${1%/*}/$2" ] || exit 3
printf '%s\n' "$2" >> "$0.calls"
printf 1 > "${1%/*}/$2"
`
	if err = os.WriteFile(stub, []byte(script), 0o700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("EXPECTED", workbench.GRPCPath(socket))
	done := make(chan error, 2)
	for range 2 {
		go func() { done <- run() }()
	}
	for range 2 {
		if err := <-done; err != nil {
			t.Fatal(err)
		}
	}
	calls, err := os.ReadFile(stub + ".calls")
	names := strings.Fields(string(calls))
	if err != nil || len(names) != 2 || names[0] == names[1] || launches.Load() != 0 {
		t.Fatalf("window calls %q, launches %d: %v", calls, launches.Load(), err)
	}
	if err = os.Chmod(in.sockets, 0o777); err != nil {
		t.Fatal(err)
	}
	refuse(workbench.ErrUnsafeSocket)
	if err = os.Chmod(in.sockets, 0o700); err != nil {
		t.Fatal(err)
	}
	if !workbench.Published(socket) {
		t.Fatal("lost published daemon")
	}
}

func TestGPUIAttachRejectsLinkedDirectoriesAndSockets(t *testing.T) {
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
	if err := os.WriteFile(stub, []byte("#!/bin/sh\nexit 3\n"), 0700); err != nil {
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
