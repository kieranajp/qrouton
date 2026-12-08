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
	opts, _ := testOptions(t)
	if err := github.WriteRepoCache([]string{"org"}, []github.Repo{
		{Org: "org", Name: "svc", SSHURL: "git@example.invalid:org/svc.git", DefaultBranch: "main"},
	}); err != nil {
		t.Fatal(err)
	}
	started := filepath.Join(t.TempDir(), "cloning")
	bin := t.TempDir()
	script := "#!/bin/sh\nif [ \"$1\" = clone ]; then for a; do target=$a; done; mkdir -p \"$target\"; : >" +
		strconv.Quote(started) + "; exec sleep 60; fi\nexit 1\n"
	if err := os.WriteFile(filepath.Join(bin, "git"), []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", bin+string(os.PathListSeparator)+os.Getenv("PATH"))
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
	waitFor(t, "the add to start cloning", func() bool {
		_, err := os.Stat(started)
		return err == nil
	})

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
	partial := filepath.Join(opts.Root, ".mirrors", "org", "svc.git.partial")
	if _, err := os.Lstat(partial); !os.IsNotExist(err) {
		t.Fatalf("Close returned before the add cleaned up its partial clone: %v", err)
	}
	if err := <-added; err == nil {
		t.Fatal("an add Close cut short reported success")
	}
}
