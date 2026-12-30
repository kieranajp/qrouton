package desktop

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strconv"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/github"
)

// Catches a Picker.Confirm handler that drops its call's context: Close waits
// for every handler, so it would wait out the whole clone, and return with the
// add's partial clone still on disk.
func TestClosingDuringAnAddReturnsOnceTheAddHasCleanedUp(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	opts, _ := testOptions(t)
	if err := github.WriteRepoCache([]string{"org"}, []github.Repo{
		{Org: "org", Name: "svc", SSHURL: "git@example.invalid:org/svc.git", DefaultBranch: "main"},
	}); err != nil {
		t.Fatal(err)
	}
	cloning := holdClones(t)
	opts.Config = &config.Config{Root: opts.Root, Orgs: []string{"org"}}
	r := newFakeRenderer()
	kernel := testWorkbench(t, r, &opts)
	in := translate(t, kernel, &opts, r)
	if err := kernel.OpenSession(opts.SessionRoot, false); err != nil {
		t.Fatal(err)
	}

	added := make(chan error, 1)
	go func() {
		added <- (&Picker{picker: in.picker}).Confirm(context.Background(), filepath.Base(opts.SessionRoot), "",
			json.RawMessage(`{"repos":[{"id":"org/svc","role":"editing","base":""}],"upgrades":[]}`))
	}()
	waitFor(t, "the add to start cloning", cloning)
	partial := filepath.Join(opts.Root, ".mirrors", "org", "svc.git.partial")
	if _, err := os.Lstat(partial); err != nil {
		t.Fatalf("the add left no partial clone to clean up: %v", err)
	}

	closed := make(chan struct{})
	go func() {
		in.Close()
		close(closed)
	}()
	select {
	case <-closed:
	case <-time.After(waitCeiling):
		t.Fatal("Close waited out the add")
	}
	if _, err := os.Lstat(partial); !os.IsNotExist(err) {
		t.Fatalf("Close returned before the add cleaned up its partial clone: %v", err)
	}
	if err := <-added; err == nil {
		t.Fatal("an add Close cut short reported success")
	}
}

// holdClones puts a git on PATH whose clone makes its target, as git does, then
// never finishes. It reports once a clone has started.
func holdClones(t *testing.T) func() bool {
	t.Helper()
	started := filepath.Join(t.TempDir(), "cloning")
	bin := t.TempDir()
	script := "#!/bin/sh\nif [ \"$1\" = clone ]; then for a; do target=$a; done; mkdir -p \"$target\"; : >" +
		strconv.Quote(started) + "; exec sleep 60; fi\nexit 1\n"
	if err := os.WriteFile(filepath.Join(bin, "git"), []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", bin+string(os.PathListSeparator)+os.Getenv("PATH"))
	return func() bool {
		_, err := os.Stat(started)
		return err == nil
	}
}

// Catches a Create that clones on a context Close does not cancel: Close
// waits for every call, so it would wait out the whole clone.
func TestClosingDuringACreateReturnsAndLeavesNoSession(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	opts, _ := testOptions(t)
	opts.SessionRoot = ""
	if err := github.WriteRepoCache([]string{"org"}, []github.Repo{
		{Org: "org", Name: "svc", SSHURL: "git@example.invalid:org/svc.git", DefaultBranch: "main"},
	}); err != nil {
		t.Fatal(err)
	}
	cloning := holdClones(t)
	opts.Config = &config.Config{Root: opts.Root, Orgs: []string{"org"}}
	r := newFakeRenderer()
	kernel := testWorkbench(t, r, &opts)
	in := translate(t, kernel, &opts, r)

	overlay := &Assembly{assembly: in.assembly}
	seed := pageOf(t)(overlay.Begin())
	entropy := seed["entropy"].(string)
	created := make(chan error, 1)
	go func() {
		created <- overlay.Create(json.RawMessage(
			`{"name":"Tidy","branchDescription":"tidy","entropy":"` + entropy + `","description":"","ticket":"","prefix":"feat","mode":"rpi","runner":"","profile":"","repos":[{"id":"org/svc","role":"editing","base":""}]}`))
	}()
	waitFor(t, "the create to start cloning", cloning)

	closed := make(chan struct{})
	go func() {
		in.Close()
		close(closed)
	}()
	select {
	case <-closed:
	case <-time.After(waitCeiling):
		t.Fatal("Close waited out the create's clone")
	}
	if err := <-created; err == nil {
		t.Fatal("a create Close cut short reported success")
	}
	if _, err := os.Stat(filepath.Join(opts.Root, "tidy-"+entropy)); !os.IsNotExist(err) {
		t.Fatalf("the cut-short create left its session directory: %v", err)
	}
}
