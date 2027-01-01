package core

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/kieranajp/qrouton/internal/gittest"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

type look struct {
	found session.Changes
	err   error
}

// Catches a clean up that loses something its user was neither shown nor warned about, at
// the check before the agent stops or the one after, and one refused for no reason.
func TestCleanupDeletesOnlyWhatWasConfirmed(t *testing.T) {
	files := func(state string) session.Changes {
		return session.Changes{Repos: []session.RepoChanges{{Name: "org/api", Total: 1}}, State: state}
	}
	unread := session.Changes{Unchecked: []string{"org/web"}, State: "unread"}
	both := files("both")
	both.Unchecked = unread.Unchecked
	looks := map[string]look{
		"the same files":  {found: files("shown")},
		"nothing":         {found: session.Changes{State: "nothing"}},
		"other files":     {found: files("other")},
		"unchecked names": {found: unread},
		"files and names": {found: both},
		"a failure":       {err: errors.New("manifest unreadable")},
	}
	for _, tc := range []struct {
		name      string
		confirmed Confirmed
		allowed   []string
	}{
		{"a list", Confirmed{State: "shown"}, []string{"the same files", "nothing"}},
		{"an empty list", Confirmed{State: "nothing"}, []string{"nothing"}},
		{"unchecked names", Confirmed{State: "unread"}, []string{"unchecked names", "nothing"}},
		{"a list, although it also claims no check", Confirmed{State: "shown", Unchecked: true}, []string{"the same files", "nothing"}},
		{"a failed check", Confirmed{Unchecked: true}, []string{"nothing", "unchecked names", "a failure"}},
		{"no check at all", Confirmed{}, []string{"the same files", "nothing", "other files", "unchecked names", "files and names", "a failure"}},
	} {
		allowed := map[string]bool{}
		for _, name := range tc.allowed {
			allowed[name] = true
		}
		for before, first := range looks {
			for after, second := range looks {
				if !allowed[before] && before != after {
					continue
				}
				t.Run(fmt.Sprintf("%s, then %s, then %s", tc.name, before, after), func(t *testing.T) {
					root := t.TempDir()
					reg, _, _ := testSessions(t, root, newStubBoot("/bin/cat"))
					dir := sessionDir(t, root, "octopus")
					if err := reg.Show("octopus"); err != nil {
						t.Fatal(err)
					}
					var running []bool
					reg.boot.changes = func(context.Context, string) (session.Changes, error) {
						running = append(running, reg.BySlug("octopus") != nil)
						if len(running) == 1 {
							return first.found, first.err
						}
						return second.found, second.err
					}
					reg.boot.cleanup = func(dir string) error { return os.RemoveAll(dir) }

					err := reg.CleanupConfirmed("octopus", tc.confirmed)
					if want := allowed[before] && allowed[after]; (err == nil) != want {
						t.Fatalf("clean up = %v, want it allowed: %v", err, want)
					}
					_, gone := os.Stat(sessionpaths.Manifest(dir))
					if err == nil {
						if !os.IsNotExist(gone) {
							t.Fatal("the session is still there")
						}
						if checks := map[bool]int{true: 0, false: 2}[tc.confirmed == Confirmed{}]; len(running) != checks {
							t.Fatalf("checked %d times, want %d", len(running), checks)
						}
						return
					}
					if gone != nil {
						t.Fatalf("a refused clean up deleted the session: %v", gone)
					}
					if !errors.Is(err, ErrCleanupRefused) {
						t.Fatalf("refusal = %v", err)
					}
					stopped := allowed[before]
					if (reg.BySlug("octopus") == nil) != stopped || strings.Contains(err.Error(), "agent has stopped") != stopped {
						t.Fatalf("stopped, want %v: %v", stopped, err)
					}
					if stopped && (len(running) != 2 || !running[0] || running[1]) {
						t.Fatalf("the checks ran with the agent running: %v, want before and after", running)
					}
				})
			}
		}
	}
}

// Catches a file lost because it was written or edited after the list was read.
func TestCleanupKeepsFilesWrittenAfterTheyWereListed(t *testing.T) {
	const parting = `trap 'echo last > "$0"; exit 0' TERM; echo > "$1"; while :; do sleep .05; done`
	// The same size and time, so that only the content tells the two apart.
	swap := func(t *testing.T, api string) {
		path := filepath.Join(api, "notes.txt")
		old, err := os.Stat(path)
		if err != nil {
			t.Fatal(err)
		}
		body, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		fresh := filepath.Join(t.TempDir(), "fresh")
		if err := errors.Join(os.WriteFile(fresh, bytes.ToUpper(body), old.Mode()),
			os.Chtimes(fresh, old.ModTime(), old.ModTime()), os.Rename(fresh, path)); err != nil {
			t.Fatal(err)
		}
	}
	for _, tc := range []struct {
		name    string
		late    bool
		between func(t *testing.T, api string)
		// stopping runs between the check before the agent stops and the one after.
		stopping func(t *testing.T, api string)
	}{
		{"as the agent stops", true, nil, nil},
		{"inside a file already listed", false, func(t *testing.T, api string) {
			gittest.WriteFile(t, api, "README.md", "edited", "twice")
		}, nil},
		{"over a file already listed, before the first check", false, swap, nil},
		{"over a file already listed, between the checks", false, nil, swap},
		{"nothing", false, nil, nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			opts, boot := testOptions(t)
			dir := sessionDir(t, opts.Root, "kraken")
			api := gittest.Worktree(t, filepath.Join(sessionpaths.Src(dir), "api"))
			manifest := session.Manifest{Slug: "kraken", Mode: session.ModeAssistant,
				Repos: []session.ManifestRepo{{Org: "org", Name: "api", WorktreePath: "src/api"}}}
			if err := session.WriteManifest(dir, manifest); err != nil {
				t.Fatal(err)
			}
			gittest.WriteFile(t, api, "README.md", "edited")
			gittest.WriteFile(t, api, "notes.txt", "listed")
			late, ready := filepath.Join(api, "late.txt"), filepath.Join(t.TempDir(), "ready")
			if tc.late {
				boot.argv = []string{"/bin/sh", "-c", parting, late, ready}
			}
			c := testWorkbench(t, newFakeClient(), opts)
			if err := c.Sessions.Show("kraken"); err != nil {
				t.Fatal(err)
			}
			if tc.late {
				if err := startTerm(c.Term, c.Sessions.Current().terminal, 80, 24); err != nil {
					t.Fatal(err)
				}
				waitFor(t, "the agent to run", func() bool { _, err := os.Stat(ready); return err == nil })
			}
			shown, err := c.Sessions.Changes(t.Context(), "kraken")
			if err != nil || len(shown.Repos) != 1 || len(shown.Unchecked) != 0 {
				t.Fatalf("listed %+v, %v", shown, err)
			}
			if tc.between != nil {
				tc.between(t, api)
			}
			if tc.stopping != nil {
				look, looks := c.Sessions.boot.changes, 0
				c.Sessions.boot.changes = func(ctx context.Context, root string) (session.Changes, error) {
					if looks++; looks == 2 {
						tc.stopping(t, api)
					}
					return look(ctx, root)
				}
			}

			err = c.Sessions.CleanupConfirmed("kraken", Confirmed{State: shown.State})
			if !tc.late && tc.between == nil && tc.stopping == nil {
				if _, gone := os.Stat(dir); err != nil || !os.IsNotExist(gone) {
					t.Fatalf("clean up = %v, %v", err, gone)
				}
				return
			}
			if !errors.Is(err, ErrCleanupRefused) {
				t.Fatalf("clean up = %v", err)
			}
			if _, err := os.Stat(filepath.Join(api, "README.md")); err != nil {
				t.Fatal(err)
			}
			if body, err := os.ReadFile(late); tc.late && (err != nil || string(body) != "last\n") {
				t.Fatalf("the agent's last file = %q, %v", body, err)
			}
		})
	}
}
