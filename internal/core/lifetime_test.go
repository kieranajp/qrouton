package core

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/vault"
	"github.com/kieranajp/qrouton/internal/workbench"
	"go.uber.org/goleak"
)

// Catches a branch listing that runs on a context the core does not own: a
// quit would wait out GitHub, and a fetch could outlive the core.
func TestABranchListingBlockedInGitHubReturnsOnceShutdownRuns(t *testing.T) {
	opts, _ := testOptions(t)
	opts.SessionRoot = ""
	kernel := testWorkbench(t, newFakeClient(), opts)
	asked := make(chan struct{})
	kernel.Repositories.repos = []github.Repo{{Org: "acme", Name: "api", DefaultBranch: "main"}}
	kernel.Repositories.gh.token = func(ctx context.Context) (string, error) {
		close(asked)
		<-ctx.Done()
		return "", ctx.Err()
	}
	listed := make(chan []string, 1)
	go func() { listed <- kernel.Repositories.Branches(context.Background(), "acme/api").GetBranches() }()
	<-asked

	kernel.Shutdown()
	select {
	case branches := <-listed:
		if len(branches) != 1 || branches[0] != "main" {
			t.Fatalf("the cut-short listing offered %v, want the default branch alone", branches)
		}
	case <-time.After(waitCeiling):
		t.Fatal("Shutdown left a branch listing waiting on GitHub")
	}
}

// Catches a sign-in probe that outlives the core: Status answers at its
// deadline, and Shutdown must still wait for the probe it left running.
func TestShutdownWaitsForAProbeStatusLeftRunningAtItsDeadline(t *testing.T) {
	opts, boot := testOptions(t)
	opts.SessionRoot = ""
	opts.Config = &config.Config{Root: opts.Root}
	boot.listed = claudeAndCodex[:1]
	kernel := testWorkbench(t, newFakeClient(), opts)
	kernel.Profiles.probeTimeout = 20 * time.Millisecond
	var finished atomic.Bool
	boot.probe = func(context.Context, string, config.RunnerProfile) launch.SignIn {
		time.Sleep(300 * time.Millisecond)
		finished.Store(true)
		return launch.SignIn{State: launch.SignInSignedIn}
	}
	defer goleak.VerifyNone(t, goleak.IgnoreCurrent())

	got, err := kernel.Profiles.Status(t.Context())
	if err != nil || len(got) != 1 || got[0].GetState() != string(launch.SignInUnknown) {
		t.Fatalf("Status = %v, %v; want the default profile unknown at the deadline", got, err)
	}
	kernel.Shutdown()
	if !finished.Load() {
		t.Fatal("Shutdown returned with a sign-in probe still running")
	}
}

// heldEmbedder has no model until ready, then holds every batch until its
// context ends or the test releases it, so a search leaves a build running.
type heldEmbedder struct {
	ready    atomic.Bool
	batching chan struct{}
	release  chan struct{}
	once     sync.Once
}

func (e *heldEmbedder) Model(context.Context) (vault.Model, error) {
	if !e.ready.Load() {
		return vault.Model{}, vault.ErrModelMissing
	}
	return vault.Model{Name: vault.OllamaModel, Digest: "held"}, nil
}

func (e *heldEmbedder) Embed(ctx context.Context, inputs []string) ([][]float32, error) {
	if len(inputs) > 1 {
		e.once.Do(func() { close(e.batching) })
		select {
		case <-e.release:
		case <-ctx.Done():
			return nil, ctx.Err()
		}
	}
	vectors := make([][]float32, len(inputs))
	for i := range vectors {
		vectors[i] = []float32{1, 0}
	}
	return vectors, nil
}

// Catches a socket search, or the index build it hands a large backlog to,
// running on a context the core does not own: either would write the vault's
// cache after Shutdown has returned.
func TestASocketSearchAndItsBuildWriteNothingAfterShutdown(t *testing.T) {
	opts, _ := testOptions(t)
	opts.SessionRoot = ""
	own := t.TempDir()
	for i := range 80 {
		note := filepath.Join(own, "s1", fmt.Sprintf("note-%02d.md", i))
		if err := os.MkdirAll(filepath.Dir(note), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(note, fmt.Appendf(nil, "# Note %d\n\nWombats dig burrow %d.\n", i, i), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	cache := filepath.Join(os.Getenv("XDG_CACHE_HOME"), vault.CacheDirName)
	embedder := &heldEmbedder{batching: make(chan struct{}), release: make(chan struct{})}
	set := vault.NewSet(embedder, cache)
	roots := []config.ThoughtsRoot{{ID: "personal", Path: own}}
	if err := set.Configure([]vault.Profile{{ID: "personal", Root: own}}); err != nil {
		t.Fatal(err)
	}
	opts.Vault = set
	kernel := testWorkbench(t, newFakeClient(), opts)
	startWorkbench(t, kernel, opts)
	embedder.ready.Store(true)

	sessionDir := t.TempDir()
	if err := os.Symlink(filepath.Join(own, "s1"), filepath.Join(sessionDir, "thoughts")); err != nil {
		t.Fatal(err)
	}
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	server, err := serveControl(socket, kernel.Windows, &SessionState{sessionRoot: sessionDir}, controlHooks{
		vault: set, thoughts: func() []config.ThoughtsRoot { return roots }, search: kernel.vaultSearch,
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = server.Close() })
	host := (workbench.Handle{Socket: socket, SessionRoot: sessionDir}).WindowHost().(workbench.VaultHost)
	if _, err := host.SearchVault(t.Context(), vault.Query{Text: "wombat burrows"}); err != nil {
		t.Fatal(err)
	}
	<-embedder.batching

	kernel.Shutdown()
	close(embedder.release)
	time.Sleep(200 * time.Millisecond)
	if entries, _ := os.ReadDir(cache); len(entries) != 0 {
		t.Fatalf("the vault's cache was written after Shutdown: %v", entries)
	}
}
