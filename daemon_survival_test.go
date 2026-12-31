package main

import (
	"bufio"
	"context"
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
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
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

// daemonClient is one client of a daemon's gRPC socket, which keeps its id and
// its place in the output when it connects again.
type daemonClient struct {
	path string
	id   string
	raw  *grpc.ClientConn
	conn grpc.ClientConnInterface
	// events is the live stream, and seq the last event taken from it.
	events grpc.ServerStreamingClient[qroutonv1.SubscribeResponse]
	seq    uint64

	terminal   string
	lifetime   string
	generation uint64
	next       uint64
}

func newDaemonClient(t *testing.T, path string, capabilities ...string) *daemonClient {
	t.Helper()
	c := &daemonClient{path: path}
	c.dial(t)
	hello, err := qroutonv1.NewWorkbenchServiceClient(c.raw).Hello(t.Context(), &qroutonv1.HelloRequest{Protocol: api.ProtocolVersion, Capabilities: capabilities})
	if err != nil {
		t.Fatal(err)
	}
	c.id = hello.GetClientId()
	return c
}

func (c *daemonClient) dial(t *testing.T) {
	t.Helper()
	raw, err := api.DialUnix(c.path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = raw.Close() })
	c.raw, c.conn = raw, api.IdentifiedBy(raw, func() string { return c.id })
}

// subscribe resumes the event stream after the last event this client took.
func (c *daemonClient) subscribe(t *testing.T, ctx context.Context, session string) {
	t.Helper()
	stream, err := qroutonv1.NewEventServiceClient(c.conn).Subscribe(ctx, &qroutonv1.SubscribeRequest{Session: &session, AfterSeq: c.seq})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := stream.Header(); err != nil {
		t.Fatal(err)
	}
	c.events = stream
}

func (c *daemonClient) event(t *testing.T) *qroutonv1.Event {
	t.Helper()
	msg, err := c.events.Recv()
	if err != nil {
		t.Fatal(err)
	}
	c.seq = max(c.seq, msg.GetEvent().GetSeq())
	return msg.GetEvent()
}

// watch finds a session's conversation. The session must be loaded.
func (c *daemonClient) watch(t *testing.T, session string) {
	t.Helper()
	snapshot, err := qroutonv1.NewEventServiceClient(c.conn).Snapshot(t.Context(), &qroutonv1.EventServiceSnapshotRequest{Session: &session})
	if err != nil {
		t.Fatal(err)
	}
	c.seq = max(c.seq, snapshot.GetSeq())
	if c.terminal = snapshot.GetChrome().GetTerminal(); c.terminal == "" {
		t.Fatal("missing terminal")
	}
}

// attach replays the conversation, from where this client left off if it was here before.
func (c *daemonClient) attach(t *testing.T) *qroutonv1.TerminalOutput {
	t.Helper()
	req := &qroutonv1.AttachRequest{TerminalId: c.terminal, Lifetime: c.lifetime}
	if c.lifetime != "" {
		req.FromOffset = &c.next
	}
	resp, err := qroutonv1.NewTerminalServiceClient(c.conn).Attach(t.Context(), req)
	if err != nil {
		t.Fatal(err)
	}
	c.lifetime, c.generation = resp.GetLifetime(), resp.GetGeneration()
	for {
		if out := c.event(t).GetTerminalOutput(); out.GetReplay() {
			c.next = out.GetOffset() + uint64(len(out.GetData()))
			return out
		}
	}
}

func (c *daemonClient) drive(t *testing.T, takeover bool) {
	t.Helper()
	resp, err := qroutonv1.NewTerminalServiceClient(c.conn).AcquireControl(t.Context(), &qroutonv1.AcquireControlRequest{TerminalId: c.terminal,
		Lifetime: c.lifetime, Size: &qroutonv1.TerminalSize{Cols: 80, Rows: 24}, Takeover: takeover})
	if err != nil {
		t.Fatal(err)
	}
	c.generation = resp.GetGeneration()
}

// answered types line and waits for the child with pid to say it back, with no
// byte of its output lost or repeated on the way.
func (c *daemonClient) answered(t *testing.T, pid int, line string) {
	t.Helper()
	if _, err := qroutonv1.NewTerminalServiceClient(c.conn).Write(t.Context(), &qroutonv1.WriteRequest{TerminalId: c.terminal,
		Lifetime: c.lifetime, Generation: c.generation, Data: []byte(line + "\n")}); err != nil {
		t.Fatal(err)
	}
	for data := ""; !strings.Contains(data, fmt.Sprintf("child %d received %s", pid, line)); {
		event := c.event(t)
		if exit := event.GetTerminalExit(); exit != nil {
			t.Fatalf("child exited: %v", exit)
		}
		out := event.GetTerminalOutput()
		if out == nil {
			continue
		}
		if out.GetReset_() || out.GetOffset() != c.next {
			t.Fatalf("output went from byte %d to %d, reset %v", c.next, out.GetOffset(), out.GetReset_())
		}
		c.next += uint64(len(out.GetData()))
		data += string(out.GetData())
	}
}

// A window client without a display, killed while it still has control.
func fixtureDesktop(t *testing.T, path string) {
	c := newDaemonClient(t, path, string(core.CapabilityWindow))
	c.subscribe(t, t.Context(), "")
	if _, err := qroutonv1.NewSessionServiceClient(c.conn).Show(t.Context(), &qroutonv1.SessionServiceShowRequest{Slug: "sample"}); err != nil {
		t.Fatal(err)
	}
	c.watch(t, "sample")
	c.attach(t)
	c.drive(t, false)
	for {
		fmt.Print(string(c.event(t).GetTerminalOutput().GetData()))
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

// Catches a daemon that dies with its window, forgets a client that drops, or
// loses that client's place in the output once the events it missed are gone.
func TestDaemonSurvivesDesktop(t *testing.T) {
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
	serving, err := daemonHello(path)
	if err != nil || serving.GetWindowCount() != 1 {
		t.Fatalf("attached desktop: %v, %v", serving, err)
	}
	client := newDaemonClient(t, path)
	client.subscribe(t, ctx, "")
	client.watch(t, "sample")
	if err := desktop.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	if err := desktop.Wait(); err == nil {
		t.Fatal("desktop exited before kill")
	}
	_, err = qroutonv1.NewWorkbenchServiceClient(client.raw).Hello(ctx, &qroutonv1.HelloRequest{Protocol: 999})
	if status.Code(err) != codes.FailedPrecondition {
		t.Fatalf("wrong protocol: %v", err)
	}
	if replay := client.attach(t); !strings.Contains(string(replay.GetData()), line) {
		t.Fatalf("replay missing original child %d: %v", pid, replay)
	}
	client.drive(t, true)
	client.answered(t, pid, "takeover")
	if err := client.raw.Close(); err != nil {
		t.Fatal(err)
	}

	// The conversation moves on, and more events pass than a daemon keeps.
	other := newDaemonClient(t, path)
	other.subscribe(t, ctx, "")
	other.watch(t, "sample")
	other.attach(t)
	other.drive(t, true)
	other.answered(t, pid, "away")
	windows := qroutonv1.NewWindowServiceClient(other.conn)
	var tab string
	for range 2 {
		opened, err := windows.OpenShell(ctx, &qroutonv1.WindowServiceOpenShellRequest{Session: "sample"})
		if err != nil {
			t.Fatal(err)
		}
		tab = opened.GetWindowId()
	}
	if err := other.raw.Close(); err != nil {
		t.Fatal(err)
	}
	flood := newDaemonClient(t, path)
	windows = qroutonv1.NewWindowServiceClient(flood.conn)
	for i := range 1200 {
		if _, err := windows.Reorder(ctx, &qroutonv1.WindowServiceReorderRequest{Session: "sample", WindowId: tab, To: int32(1 + i%2)}); err != nil {
			t.Fatal(err)
		}
	}
	if now, err := daemonHello(path); err != nil || now.GetWindowCount() != 0 || now.GetInstanceId() != serving.GetInstanceId() {
		t.Fatalf("both closed: %v, %v, want the same daemon with no windows", now, err)
	}

	client.dial(t)
	client.subscribe(t, ctx, "sample")
	if first := client.event(t); first.GetResync() == nil {
		t.Fatalf("the missed events were still held, so this proves nothing: %v", first)
	}
	left := client.next
	replay := client.attach(t)
	if replay.GetOffset() != left || replay.GetReset_() || !strings.Contains(string(replay.GetData()), fmt.Sprintf("child %d received away", pid)) {
		t.Fatalf("back at byte %d, the client was sent %v", left, replay)
	}
	client.drive(t, true)
	client.answered(t, pid, "reconnected")
	if err := client.raw.Close(); err != nil {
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
