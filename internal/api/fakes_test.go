package api

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/vault"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
)

// fakeOllama has no model and holds a pull open until its context ends.
type fakeOllama struct {
	probes atomic.Int32
	pulled chan struct{}
	ended  chan struct{}
}

func newFakeOllama() *fakeOllama {
	return &fakeOllama{pulled: make(chan struct{}, 1), ended: make(chan struct{}, 1)}
}

func (f *fakeOllama) Model(context.Context) (vault.Model, error) {
	f.probes.Add(1)
	return vault.Model{}, vault.ErrModelMissing
}

func (f *fakeOllama) Pull(ctx context.Context, _ func(vault.PullProgress)) error {
	f.pulled <- struct{}{}
	<-ctx.Done()
	f.ended <- struct{}{}
	return ctx.Err()
}

// serve starts a core over ollama on a socket of its own and serves it, closing
// both when the test ends.
func serve(t *testing.T, ollama core.OllamaClient) *InProcess {
	t.Helper()
	hub := NewHub()
	return serveHub(t, ollama, hub, hub)
}

// serveHub serves hub over a core that publishes its own events to events.
func serveHub(t *testing.T, ollama core.OllamaClient, events core.Events, hub *Hub) *InProcess {
	t.Helper()
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Remove(socket) })
	root := t.TempDir()
	remote := NewRemote(hub)
	p, err := Serve(core.New(core.Options{Root: root, Config: &config.Config{Root: root}, Ollama: ollama}, remote, events), remote, socket, "test-build")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(p.Close)
	return p
}

// hello identifies a client on p and returns a connection carrying its id.
func hello(t *testing.T, p *InProcess) grpc.ClientConnInterface {
	t.Helper()
	resp, err := qroutonv1.NewWorkbenchServiceClient(p.Conn).Hello(context.Background(), &qroutonv1.HelloRequest{Protocol: ProtocolVersion, ClientName: "test"})
	if err != nil {
		t.Fatal(err)
	}
	return Identified(p.Conn, resp.GetClientId())
}

// clientOf is the id conn sends with every call.
func clientOf(t *testing.T, conn grpc.ClientConnInterface) string {
	t.Helper()
	return conn.(identified).id()
}

const benchSlug = "octopus"

// bench is a served core with one session open, on a machine whose gh is signed
// out and writes to asked. A test drives it over raw gRPC, as a window does.
type bench struct {
	p        *InProcess
	launcher *benchLauncher
	cfg      *config.Config
	root     string
	dir      string
	asked    string
}

// benchLauncher runs argv as every agent and remembers the control socket it was given.
type benchLauncher struct {
	fakeLauncher
	argv  []string
	shell []string

	mu     sync.Mutex
	agents int
	socket string
}

func (l *benchLauncher) Agent(req core.AgentRequest) (core.AgentCommand, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.agents++
	l.socket = req.Socket
	return core.AgentCommand{Argv: l.argv, Env: os.Environ(), RunnerID: req.RunnerID, ProfileID: req.ProfileID}, nil
}

func (l *benchLauncher) Shell(string) []string { return l.shell }

func (l *benchLauncher) booted() (agents int, socket string) {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.agents, l.socket
}

// serveBench serves a core opened on octopus, whose manifest, launcher and
// options change may edit first.
func serveBench(t *testing.T, change func(*bench, *core.Options, *session.Manifest)) *bench {
	t.Helper()
	bin := t.TempDir()
	b := &bench{root: t.TempDir(), asked: filepath.Join(t.TempDir(), "asked"),
		launcher: &benchLauncher{fakeLauncher: fakeLauncher{runners: installed}, argv: []string{"/bin/cat"}, shell: []string{"/bin/cat"}}}
	if err := os.WriteFile(filepath.Join(bin, "gh"), []byte("#!/bin/sh\necho gh >> '"+b.asked+"'\nexit 1\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", bin+string(os.PathListSeparator)+os.Getenv("PATH"))
	t.Setenv(github.TokenEnvVar(), "")
	for _, name := range []string{"HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME"} {
		t.Setenv(name, t.TempDir())
	}
	b.cfg = &config.Config{Root: b.root, Orgs: []string{"acme"}}
	opts := core.Options{Root: b.root, Config: b.cfg, Launcher: b.launcher,
		GitHubCredential: func(context.Context) (github.Credential, string) { return github.CredentialSignedOut, "" }}
	manifest := session.Manifest{Slug: benchSlug, Mode: session.ModeAssistant}
	if change != nil {
		change(b, &opts, &manifest)
	}
	if err := config.Save(b.cfg); err != nil {
		t.Fatal(err)
	}
	b.dir = b.session(t, manifest)
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Remove(socket) })
	if b.p, err = Start(opts, socket, "test-build"); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(b.p.Close)
	if _, err := qroutonv1.NewSessionServiceClient(hello(t, b.p)).Show(t.Context(), &qroutonv1.SessionServiceShowRequest{Slug: benchSlug}); err != nil {
		t.Fatal(err)
	}
	return b
}

// session writes a session to disk under the bench's root.
func (b *bench) session(t *testing.T, m session.Manifest) string {
	t.Helper()
	dir := filepath.Join(b.root, m.Slug)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := session.WriteManifest(dir, m); err != nil {
		t.Fatal(err)
	}
	return dir
}

// agent is the open session's own control socket, which its agent opens tabs through.
func (b *bench) agent(t *testing.T) workbench.WindowHost {
	t.Helper()
	var socket string
	eventually(t, "the session's control socket", func() bool {
		_, socket = b.launcher.booted()
		return socket != "" && workbench.Answered(socket)
	})
	return workbench.Handle{Socket: socket, SessionRoot: b.dir}.WindowHost()
}

func (b *bench) open(t *testing.T, opts workbench.WindowOptions) string {
	t.Helper()
	opts.Cwd = b.dir
	id, err := b.agent(t).Open(t.Context(), opts)
	if err != nil {
		t.Fatal(err)
	}
	return id
}

func (b *bench) write(t *testing.T, name, text string) string {
	t.Helper()
	path := filepath.Join(b.dir, name)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(text), 0o644); err != nil {
		t.Fatal(err)
	}
	return path
}

// document opens a session file as a Markdown tab.
func (b *bench) document(t *testing.T, source, text string) string {
	t.Helper()
	b.write(t, source, text)
	return b.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Label: filepath.Base(source),
		Source: source, Content: text, Format: workbench.FormatMarkdown})
}

// gallery opens session files as one gallery tab.
func (b *bench) gallery(t *testing.T, sources ...string) string {
	t.Helper()
	var assets []workbench.AssetRef
	for _, source := range sources {
		assets = append(assets, workbench.AssetRef{Source: source})
	}
	return b.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets, Assets: assets})
}

func (b *bench) tabs(t *testing.T) []string {
	t.Helper()
	var ids []string
	for _, tab := range b.p.core.Windows.Surfaces(benchSlug).Tabs {
		ids = append(ids, tab.ID)
	}
	return ids
}

// conversation is the open session's own terminal.
func (b *bench) conversation() string { return b.p.core.Windows.Terminals(benchSlug)[0].ID }

// window is a client holding a live event stream.
type window struct {
	grpc.ClientConnInterface
	stream grpc.ServerStreamingClient[qroutonv1.SubscribeResponse]
}

// watch subscribes a new client to session, or to the whole workbench when it
// is nil. Its stream ends after ten seconds, so a missing event cannot hang.
func watch(t *testing.T, p *InProcess, session *string) window {
	t.Helper()
	return subscribeAs(t, p, &qroutonv1.SubscribeRequest{Session: session})
}

func subscribeAs(t *testing.T, p *InProcess, req *qroutonv1.SubscribeRequest) window {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	t.Cleanup(cancel)
	conn := hello(t, p)
	stream, err := qroutonv1.NewEventServiceClient(conn).Subscribe(ctx, req)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := stream.Header(); err != nil {
		t.Fatal(err)
	}
	return window{conn, stream}
}

// until skips events to the first one accept takes.
func (w window) until(t *testing.T, what string, accept func(*qroutonv1.Event) bool) *qroutonv1.Event {
	t.Helper()
	for {
		resp, err := w.stream.Recv()
		if err != nil {
			t.Fatalf("waiting for %s: %v", what, err)
		}
		if accept(resp.GetEvent()) {
			return resp.GetEvent()
		}
	}
}

// attach watches a terminal and returns its lifetime.
func (w window) attach(t *testing.T, id string) string {
	t.Helper()
	resp, err := qroutonv1.NewTerminalServiceClient(w).Attach(t.Context(), &qroutonv1.AttachRequest{TerminalId: id})
	if err != nil {
		t.Fatal(err)
	}
	return resp.GetLifetime()
}

// drive attaches to a terminal and takes its input, returning the lifetime and grant.
func (w window) drive(t *testing.T, id string) (string, uint64) {
	t.Helper()
	lifetime := w.attach(t, id)
	resp, err := qroutonv1.NewTerminalServiceClient(w).AcquireControl(t.Context(), &qroutonv1.AcquireControlRequest{
		TerminalId: id, Lifetime: lifetime, Size: &qroutonv1.TerminalSize{Cols: 80, Rows: 24}})
	if err != nil {
		t.Fatal(err)
	}
	return lifetime, resp.GetGeneration()
}

func eventually(t *testing.T, what string, done func() bool) {
	t.Helper()
	for deadline := time.Now().Add(10 * time.Second); !done(); time.Sleep(5 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatalf("timed out waiting for %s", what)
		}
	}
}

// holds waits for a file to contain want.
func holds(t *testing.T, path, want string) {
	t.Helper()
	eventually(t, path+" to hold "+want, func() bool {
		got, err := os.ReadFile(path)
		return err == nil && strings.Contains(string(got), want)
	})
}
