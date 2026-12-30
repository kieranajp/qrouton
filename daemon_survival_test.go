package main

import (
	"bufio"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net/http"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
)

type fixturePorts struct{ workbenchPorts }

func (fixturePorts) Agent(core.AgentRequest) (core.AgentCommand, error) {
	return core.AgentCommand{Argv: []string{"/bin/sh", "-c", `echo "started $$"; while read -r line; do echo "child $$ received $line"; done`}}, nil
}

// fixtureReleaseEnv makes the helper an old release with a newer one out.
const fixtureReleaseEnv = "QROUTON_TEST_RELEASE"

// fixtureRelease answers once the file it names exists, so a client can connect first.
type fixtureRelease string

func (f fixtureRelease) RoundTrip(req *http.Request) (*http.Response, error) {
	for {
		if _, err := os.Stat(string(f)); err == nil {
			break
		}
		select {
		case <-req.Context().Done():
			return nil, req.Context().Err()
		case <-time.After(10 * time.Millisecond):
		}
	}
	return &http.Response{StatusCode: http.StatusOK, Header: http.Header{},
		Body: io.NopCloser(strings.NewReader(`{"tag_name":"v1.8.0","html_url":"https://example.com/v1.8.0"}`))}, nil
}

// Neither helper can publish into a developer's real per-user directory.
func TestDaemonHelper(t *testing.T) {
	socket := os.Getenv("QROUTON_TEST_SOCKET")
	switch os.Getenv("QROUTON_TEST_PROCESS") {
	case "daemon":
		ctx, stop := signal.NotifyContext(t.Context(), syscall.SIGTERM)
		defer stop()
		cfg := &config.Config{Root: filepath.Dir(socket), Welcomed: true}
		ports := workbenchPorts{cfg: cfg, spec: launch.WorkbenchSpec{Socket: socket}}
		opts := core.Options{Root: cfg.Root, Config: cfg, Launcher: fixturePorts{ports}}
		if os.Getenv(fixtureReleaseEnv) != "" {
			opts.Version, opts.GitHubClient = "1.7.0", &http.Client{Transport: fixtureRelease(filepath.Join(cfg.Root, "release"))}
		}
		if err := newDaemon(ports).serve(ctx, opts, func(string, func() error) error {
			fmt.Println("ready")
			return nil
		}, func(string) error { return nil }); err != nil {
			t.Fatal(err)
		}
	case "desktop":
		fixtureDesktop(t, workbench.GRPCPath(socket))
	}
}

// A window client without a display, killed while it still has control.
func fixtureDesktop(t *testing.T, path string) {
	ctx := t.Context()
	raw, err := api.DialUnix(path)
	if err != nil {
		t.Fatal(err)
	}
	defer raw.Close()
	hello, err := qroutonv1.NewWorkbenchServiceClient(raw).Hello(ctx, &qroutonv1.HelloRequest{
		Protocol: api.ProtocolVersion, Capabilities: []string{string(core.CapabilityWindow)},
	})
	if err != nil {
		t.Fatal(err)
	}
	conn := api.Identified(raw, hello.GetClientId())
	events := qroutonv1.NewEventServiceClient(conn)
	dashboard := ""
	stream, err := events.Subscribe(ctx, &qroutonv1.SubscribeRequest{Session: &dashboard})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := stream.Header(); err != nil {
		t.Fatal(err)
	}
	if _, err := qroutonv1.NewSessionServiceClient(conn).Show(ctx, &qroutonv1.SessionServiceShowRequest{Slug: "sample"}); err != nil {
		t.Fatal(err)
	}
	snapshot, err := events.Snapshot(ctx, &qroutonv1.EventServiceSnapshotRequest{})
	if err != nil {
		t.Fatal(err)
	}
	id := snapshot.GetChrome().GetTerminal()
	terms := qroutonv1.NewTerminalServiceClient(conn)
	attached, err := terms.Attach(ctx, &qroutonv1.AttachRequest{TerminalId: id})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := terms.AcquireControl(ctx, &qroutonv1.AcquireControlRequest{TerminalId: id, Lifetime: attached.GetLifetime(), Size: &qroutonv1.TerminalSize{Cols: 80, Rows: 24}}); err != nil {
		t.Fatal(err)
	}
	for {
		msg, err := stream.Recv()
		if err != nil {
			t.Fatal(err)
		}
		fmt.Print(string(msg.GetEvent().GetTerminalOutput().GetData()))
	}
}

func startFixtureProcess(t *testing.T, ctx context.Context, socket, role string) (*exec.Cmd, string) {
	t.Helper()
	cmd := exec.CommandContext(ctx, os.Args[0], "-test.run=^TestDaemonHelper$")
	cmd.Env = append(os.Environ(), "QROUTON_TEST_PROCESS="+role, "QROUTON_TEST_SOCKET="+socket)
	cmd.Stderr = os.Stderr
	if role == "daemon" {
		cmd.Cancel = func() error { return cmd.Process.Signal(syscall.SIGTERM) }
		cmd.WaitDelay = 5 * time.Second
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if cmd.ProcessState == nil {
			_ = cmd.Process.Signal(syscall.SIGTERM)
			if err := cmd.Wait(); err != nil && ctx.Err() == nil {
				t.Error(err)
			}
		}
	})
	line, err := bufio.NewReader(stdout).ReadString('\n')
	if err != nil {
		t.Fatalf("%s startup: %v, %q", role, err, line)
	}
	return cmd, strings.TrimSpace(line)
}

func TestDaemonSurvivesDesktop(t *testing.T) {
	probe := os.Getenv("QROUTON_TEST_PROBE")
	if probe == "" {
		t.Skip("set QROUTON_TEST_PROBE to the Rust probe")
	}
	socket := fixtureSocket(t)
	path := workbench.GRPCPath(socket)
	root := filepath.Join(filepath.Dir(socket), "sample")
	if err := os.Mkdir(root, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := session.WriteManifest(root, session.Manifest{Slug: "sample", Mode: session.ModeAssistant}); err != nil {
		t.Fatal(err)
	}
	t.Setenv("HOME", t.TempDir())
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	ctx, cancel := context.WithTimeout(t.Context(), 45*time.Second)
	t.Cleanup(cancel)
	host, line := startFixtureProcess(t, ctx, socket, "daemon")
	if line != "ready" {
		t.Fatal(line)
	}
	desktop, line := startFixtureProcess(t, ctx, socket, "desktop")
	var pid int
	if _, err := fmt.Sscanf(line, "started %d", &pid); err != nil || pid <= 0 {
		t.Fatalf("desktop startup: %q", line)
	}
	if window, err := daemonWindows(path); err != nil || window != 1 {
		t.Fatalf("attached desktop: %v, %v", window, err)
	}
	cmd := exec.CommandContext(ctx, probe, path)
	cmd.Stderr = os.Stderr
	stdin, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		if cmd.ProcessState == nil {
			_ = stdin.Close()
			_ = cmd.Wait()
		}
	})
	dec := json.NewDecoder(stdout)
	call := func(line string) map[string]any {
		t.Helper()
		if _, err := fmt.Fprintln(stdin, line); err != nil {
			t.Fatal(err)
		}
		var reply map[string]any
		if err := dec.Decode(&reply); err != nil || reply["error"] != nil {
			t.Fatalf("%s: %v, %v", line, reply, err)
		}
		return reply
	}
	instance := call("hello")["instance"]
	id, ok := call("watch sample")["terminal"].(string)
	if !ok || id == "" {
		t.Fatal("missing terminal")
	}
	if err := desktop.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	if err := desktop.Wait(); err == nil {
		t.Fatal("desktop exited before kill")
	}
	bad := exec.CommandContext(ctx, probe, path, "999")
	if out, err := bad.Output(); err == nil || !strings.Contains(string(out), "FailedPrecondition") {
		t.Fatalf("wrong protocol: %s, %v", out, err)
	}
	call("attach " + id)
	replay := call("read")
	if replay["replay"] != true || !strings.Contains(fmt.Sprint(replay["data"]), line) {
		t.Fatalf("replay missing original child %d: %v", pid, replay)
	}
	call("acquire 80 24 takeover")
	assertInput := func(input string) {
		t.Helper()
		call("write " + input)
		var data string
		for !strings.Contains(data, fmt.Sprintf("child %d received %s", pid, input)) {
			out := call("read")
			if out["exit"] != nil {
				t.Fatalf("child exited: %v", out)
			}
			data += fmt.Sprint(out["data"])
		}
	}
	assertInput("takeover")
	call("disconnect")
	if window, err := daemonWindows(path); err != nil || window != 0 {
		t.Fatalf("both closed: %v, %v", window, err)
	}
	if got := call("reconnect")["instance"]; got != instance {
		t.Fatalf("daemon changed: %v to %v", instance, got)
	}
	assertInput("reconnected")
	_ = stdin.Close()
	if err := cmd.Wait(); err != nil {
		t.Fatal(err)
	}
	if err := host.Process.Signal(syscall.SIGTERM); err != nil {
		t.Fatal(err)
	}
	if err := host.Wait(); err != nil {
		t.Fatal(err)
	}
	if workbench.Answered(path) || workbench.Answered(socket) {
		t.Fatal("daemon still listening after shutdown")
	}
}
