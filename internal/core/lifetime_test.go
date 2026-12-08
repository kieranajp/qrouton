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

// heldEmbedder has no model for the warm's first probe, so only a search
// embeds, then holds every batch until its context ends or the test releases it.
type heldEmbedder struct {
	probes   atomic.Int32
	batching chan struct{}
	release  chan struct{}
	once     sync.Once
	// held is true while a batch waits.
	held atomic.Bool
}

func (e *heldEmbedder) Model(context.Context) (vault.Model, error) {
	if e.probes.Add(1) == 1 {
		return vault.Model{}, vault.ErrModelMissing
	}
	return vault.Model{Name: vault.OllamaModel, Digest: "held"}, nil
}

func (e *heldEmbedder) Embed(ctx context.Context, inputs []string) ([][]float32, error) {
	if len(inputs) > 1 {
		e.held.Store(true)
		defer e.held.Store(false)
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

// searchedVault is a started core whose vault indexes notes notes, and a socket
// host searching it, with an embedder that holds every batch.
func searchedVault(t *testing.T, notes int) (*Core, workbench.VaultHost, *heldEmbedder, string) {
	t.Helper()
	opts, _ := testOptions(t)
	opts.SessionRoot = ""
	own := t.TempDir()
	for i := range notes {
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
	waitFor(t, "the warm to find no model", func() bool { return embedder.probes.Load() > 0 })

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
	return kernel, (workbench.Handle{Socket: socket, SessionRoot: sessionDir}).WindowHost().(workbench.VaultHost), embedder, cache
}

// Catches the index build a search hands a large backlog to running on a
// context the core does not own: it would write the vault's cache after
// Shutdown has returned.
func TestASocketSearchAndItsBuildWriteNothingAfterShutdown(t *testing.T) {
	kernel, host, embedder, cache := searchedVault(t, 80)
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

// Catches a socket search Shutdown neither cancels nor waits for: still
// embedding a small backlog itself, it would go on to save the vault's cache
// after Shutdown has returned.
func TestShutdownCancelsAndWaitsForASocketSearchStillEmbedding(t *testing.T) {
	kernel, host, embedder, _ := searchedVault(t, 10)
	searched := make(chan error, 1)
	go func() {
		_, err := host.SearchVault(context.Background(), vault.Query{Text: "wombat burrows"})
		searched <- err
	}()
	<-embedder.batching

	kernel.Shutdown()
	stillEmbedding := embedder.held.Load()
	close(embedder.release)
	<-searched
	if stillEmbedding {
		t.Fatal("Shutdown returned with a socket search still embedding")
	}
}
