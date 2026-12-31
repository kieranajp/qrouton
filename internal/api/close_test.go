package api

import (
	"context"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
	"go.uber.org/goleak"
)

// Catches a goroutine from the server, its connection, a live subscriber or the
// core that outlives Close, free to write after the workbench has gone.
func TestCloseLeavesNoGoroutineBehind(t *testing.T) {
	defer goleak.VerifyNone(t, goleak.IgnoreCurrent())
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	defer os.Remove(socket)
	root := t.TempDir()
	ollama := newFakeOllama()
	p, err := Start(core.Options{Root: root, Config: &config.Config{Root: root}, Ollama: ollama}, socket, "test-build")
	if err != nil {
		t.Fatal(err)
	}
	client := qroutonv1.NewOllamaServiceClient(hello(t, p))
	if _, err := client.Pull(context.Background(), &qroutonv1.PullRequest{}); err != nil {
		t.Fatal(err)
	}
	arrives(t, ollama.pulled, "the pull never started")
	stream, err := qroutonv1.NewEventServiceClient(hello(t, p)).Subscribe(context.Background(), &qroutonv1.SubscribeRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := stream.Header(); err != nil {
		t.Fatal(err)
	}
	p.Close()
	p.Close()
}

// holdClones puts a git on PATH whose clone makes its target, as git does, then
// never finishes. The path it returns exists once a clone has started.
func holdClones(t *testing.T) string {
	t.Helper()
	started, bin := filepath.Join(t.TempDir(), "cloning"), t.TempDir()
	script := "#!/bin/sh\nif [ \"$1\" = clone ]; then for a; do target=$a; done; mkdir -p \"$target\"; echo clone >" +
		strconv.Quote(started) + "; exec sleep 60; fi\nexit 1\n"
	if err := os.WriteFile(filepath.Join(bin, "git"), []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", bin+string(os.PathListSeparator)+os.Getenv("PATH"))
	return started
}

// serveHeldClones serves a core that knows acme/api and can never finish cloning it.
func serveHeldClones(t *testing.T) (*bench, string) {
	t.Helper()
	b := serveBench(t, func(b *bench, _ *core.Options, _ *session.Manifest) {
		if err := github.WriteRepoCache(b.cfg.Orgs, []github.Repo{
			{Org: "acme", Name: "api", SSHURL: "git@example.invalid:acme/api.git", DefaultBranch: "main"},
		}); err != nil {
			t.Fatal(err)
		}
	})
	return b, holdClones(t)
}

// closes fails when Close waits for work it should have cut short.
func (b *bench) closes(t *testing.T, limit time.Duration) {
	t.Helper()
	closed := make(chan struct{})
	go func() {
		b.p.Close()
		close(closed)
	}()
	select {
	case <-closed:
	case <-time.After(limit):
		t.Fatal("Close waited out the work in progress")
	}
}

// Catches a Confirm that drops its call's context: Close waits for every call,
// so it would wait out the whole clone.
func TestClosingDuringAnAddReturnsOnceTheAddHasCleanedUp(t *testing.T) {
	b, cloning := serveHeldClones(t)
	picker := qroutonv1.NewPickerServiceClient(hello(t, b.p))
	added := make(chan error, 1)
	go func() {
		_, err := picker.Confirm(context.Background(), &qroutonv1.PickerServiceConfirmRequest{Slug: benchSlug,
			Input: &qroutonv1.PickerInput{Repos: []*qroutonv1.RepoPick{{Id: "acme/api", Role: "editing"}}}})
		added <- err
	}()
	holds(t, cloning, "clone")
	partial := filepath.Join(b.root, ".mirrors", "acme", "api.git.partial")
	if _, err := os.Lstat(partial); err != nil {
		t.Fatalf("the add left no partial clone to clean up: %v", err)
	}
	b.closes(t, 20*time.Second)
	if _, err := os.Lstat(partial); !os.IsNotExist(err) {
		t.Fatalf("Close returned before the add cleaned up its partial clone: %v", err)
	}
	if err := <-added; err == nil {
		t.Fatal("an add Close cut short reported success")
	}
}

// Catches a Create that clones on a context Close does not cancel, or that
// leaves half a session on disk.
func TestClosingDuringACreateReturnsAndLeavesNoSession(t *testing.T) {
	b, cloning := serveHeldClones(t)
	assembler := qroutonv1.NewAssemblyServiceClient(hello(t, b.p))
	begun, err := assembler.Begin(t.Context(), &qroutonv1.AssemblyServiceBeginRequest{})
	if err != nil {
		t.Fatal(err)
	}
	entropy := begun.GetSeed().GetEntropy()
	created := make(chan error, 1)
	go func() {
		_, err := assembler.Create(context.Background(), &qroutonv1.AssemblyServiceCreateRequest{Draft: &qroutonv1.DraftInput{Name: "Tidy",
			BranchDescription: "tidy", Entropy: entropy, Prefix: "feat", Mode: "rpi", Repos: []*qroutonv1.RepoPick{{Id: "acme/api", Role: "editing"}}}})
		created <- err
	}()
	holds(t, cloning, "clone")
	b.closes(t, 20*time.Second)
	if err := <-created; err == nil {
		t.Fatal("a create Close cut short reported success")
	}
	if _, err := os.Stat(filepath.Join(b.root, "tidy-"+entropy)); !os.IsNotExist(err) {
		t.Fatalf("the cut-short create left its session directory: %v", err)
	}
}

// Catches a Close that stops the core under a switch still draining its agent,
// which leaves the manifest naming one account and the conversation another.
func TestClosingDuringAnAccountSwitchWaitsForTheSwitch(t *testing.T) {
	const conversation = "b8aaffa4-120a-4a6d-bf40-cc703dc147b8"
	signalled := filepath.Join(t.TempDir(), "signalled")
	profiles := map[string]string{"a": t.TempDir(), "b": t.TempDir()}
	b := serveBench(t, func(b *bench, _ *core.Options, m *session.Manifest) {
		b.launcher.argv = []string{"/bin/sh", "-c",
			`trap 'echo signalled > "$0"' HUP TERM; echo ready > "$0"; while :; do sleep 0.05; done`, signalled}
		b.cfg.Profiles = map[string][]config.RunnerProfile{"claude": {{ID: "a", Label: "a", Dir: profiles["a"]}, {ID: "b", Label: "b", Dir: profiles["b"]}}}
		m.Runner, m.Profile = "claude", "a"
	})
	transcript := filepath.Join(profiles["a"], "projects", "-octopus", conversation+".jsonl")
	if err := os.MkdirAll(filepath.Dir(transcript), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(transcript, []byte("root\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := session.RecordConversation(b.dir, session.Conversation{ID: conversation, Transcript: transcript}); err != nil {
		t.Fatal(err)
	}
	w := watch(t, b.p, nil)
	w.drive(t, b.conversation())
	holds(t, signalled, "ready")

	switched := make(chan error, 1)
	go func() {
		_, err := qroutonv1.NewSessionServiceClient(w).SwitchProfile(context.Background(), &qroutonv1.SessionServiceSwitchProfileRequest{Slug: benchSlug, Profile: "b"})
		switched <- err
	}()
	holds(t, signalled, "signalled")
	b.closes(t, 40*time.Second)

	if agents, _ := b.launcher.booted(); agents != 2 {
		t.Fatalf("Close returned with %d agents asked for, want the switch's replacement too", agents)
	}
	m, err := session.Load(b.dir)
	if err != nil {
		t.Fatal(err)
	}
	record, ok := session.ReadConversation(b.dir)
	if m.Profile != "b" || !ok || !strings.HasPrefix(record.Transcript, profiles["b"]+string(filepath.Separator)) {
		t.Fatalf("after Close the manifest names %q and the record %q", m.Profile, record.Transcript)
	}
	select {
	case <-switched:
	case <-time.After(5 * time.Second):
		t.Fatal("the switch call never returned")
	}
}
