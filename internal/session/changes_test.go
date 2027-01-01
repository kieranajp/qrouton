package session

import (
	"context"
	"errors"
	"fmt"
	"maps"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

// changedSession is a session holding org/api and org/web, both clean.
func changedSession(t *testing.T) (root, dir string, checkouts map[string]string) {
	t.Helper()
	requireGit(t)
	root, m := createdSession(t, selection(t, "api", RepoRoleEditing), selection(t, "web", RepoRoleReference))
	dir = filepath.Join(root, m.Slug)
	return root, dir, map[string]string{"api": m.Repos[0].Dir(dir), "web": m.Repos[1].Dir(dir)}
}

func put(t *testing.T, path, text string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(text), 0o644); err != nil {
		t.Fatal(err)
	}
}

func findChanges(t *testing.T, root, dir string) Changes {
	t.Helper()
	found, err := FindChanges(t.Context(), root, dir)
	if err != nil {
		t.Fatal(err)
	}
	if found.State == "" {
		t.Fatal("an answer with no fingerprint reads as an old daemon's")
	}
	return found
}

func listed(changes RepoChanges) map[string]FileState {
	files := map[string]FileState{}
	for _, file := range changes.Files {
		files[file.Path] = file.State
	}
	return files
}

// Catches a file that a clean up would delete missing from the list, or named wrongly.
func TestUncommittedFilesAreEachListedWithWhatHappened(t *testing.T) {
	t.Parallel()
	root, dir, repos := changedSession(t)
	api := repos["api"]
	if found := findChanges(t, root, dir); !found.Clean() {
		t.Fatalf("clean checkouts = %+v", found)
	}
	for _, name := range []string{"edited", "gone", "moved", "untracked", "swapped/inner"} {
		put(t, filepath.Join(api, name), name+"\n")
	}
	gitIn(t, api, "add", ".")
	gitIn(t, api, "-c", "user.name=T", "-c", "user.email=t@example.test", "commit", "-qm", "files")
	// A user's own settings must not hide files.
	gitIn(t, api, "config", "status.showUntrackedFiles", "no")
	gitIn(t, api, "config", "status.renames", "true")
	gitIn(t, api, "config", "core.fsmonitor", "printf 'token\\0'")

	put(t, filepath.Join(api, "edited"), "edited again\n")
	if err := os.Remove(filepath.Join(api, "gone")); err != nil {
		t.Fatal(err)
	}
	gitIn(t, api, "mv", "moved", "renamed")
	gitIn(t, api, "rm", "-q", "--cached", "untracked")
	put(t, filepath.Join(api, "staged"), "staged\n")
	gitIn(t, api, "add", "staged")
	put(t, filepath.Join(api, "folder", "deep", "a b.txt"), "x")
	put(t, filepath.Join(api, "line\nbreak"), "x")
	odd := "caf\xe9"
	if err := os.WriteFile(filepath.Join(api, odd), []byte("x"), 0o644); err != nil {
		odd = "" // Some filesystems refuse a name that is not UTF-8.
	}
	if err := os.RemoveAll(filepath.Join(api, "swapped")); err != nil {
		t.Fatal(err)
	}
	outside := t.TempDir()
	put(t, filepath.Join(outside, "secret"), "x")
	if err := os.Symlink(outside, filepath.Join(api, "swapped")); err != nil {
		t.Fatal(err)
	}
	put(t, filepath.Join(api, "nested", "work.txt"), "x")
	gitIn(t, filepath.Join(api, "nested"), "init", "-q")
	gitIn(t, api, "init", "-q", "bare nested")

	want := map[string]FileState{
		"edited": FileChanged, "gone": FileDeleted, "moved": FileDeleted, "renamed": FileNew,
		"untracked": FileChanged, "staged": FileNew, "folder/deep/a b.txt": FileNew, "line\nbreak": FileNew,
		"swapped/inner": FileDeleted, "swapped": FileNew, "nested/work.txt": FileNew, "bare nested/": FileNew,
	}
	if odd != "" {
		want[odd] = FileNew
	}
	found := findChanges(t, root, dir)
	if len(found.Repos) != 1 || found.Repos[0].Name != "org/api" || len(found.Unchecked) != 0 {
		t.Fatalf("changes = %+v", found)
	}
	if got := listed(found.Repos[0]); !maps.Equal(got, want) || found.Repos[0].Total != len(want) {
		t.Fatalf("%d files = %q\nwant %q", found.Repos[0].Total, got, want)
	}
}

// Catches a change that leaves the list alike going unnoticed, and a second look at the
// same files reading as a change.
func TestTheStateMovesWithEveryChangeToWhatWouldBeLost(t *testing.T) {
	t.Parallel()
	root, dir, repos := changedSession(t)
	api := repos["api"]
	file := filepath.Join(api, "README.md")
	link, nested := filepath.Join(api, "link"), filepath.Join(api, "nested", "src", "work.txt")
	put(t, file, "one\n")
	put(t, filepath.Join(api, "gone"), "one\n")
	put(t, nested, "one\n")
	gitIn(t, filepath.Join(api, "nested"), "init", "-q")
	if err := os.Symlink("one", link); err != nil {
		t.Fatal(err)
	}
	stamp := time.Now().Add(-time.Hour)
	edits := []struct {
		name string
		edit func() error
	}{
		{"a longer file", func() error { return os.WriteFile(file, []byte("longer\n"), 0o644) }},
		{"a new time", func() error { return os.Chtimes(file, stamp, stamp) }},
		{"a new mode", func() error { return os.Chmod(file, 0o755) }},
		{"a link pointed elsewhere", func() error { return errors.Join(os.Remove(link), os.Symlink("two", link)) }},
		{"a file in a nested repository", func() error { return os.WriteFile(nested, []byte("longer\n"), 0o644) }},
		{"a staged file", func() error { gitIn(t, api, "add", "README.md"); return nil }},
		{"a removed file", func() error { return os.Remove(filepath.Join(api, "gone")) }},
		{"another repository", func() error { return os.WriteFile(filepath.Join(repos["web"], "new"), nil, 0o644) }},
	}
	before := findChanges(t, root, dir).State
	for _, step := range edits {
		if again := findChanges(t, root, dir).State; again != before {
			t.Fatalf("before %s: looking twice gave two states", step.name)
		}
		if err := step.edit(); err != nil {
			t.Fatal(err)
		}
		after := findChanges(t, root, dir).State
		if after == before {
			t.Errorf("%s left the state as it was", step.name)
		}
		before = after
	}
}

// swapIn puts other text of the same length at path, in a new file with the old one's times.
func swapIn(t *testing.T, path, text string) {
	t.Helper()
	old, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if old.Size() != int64(len(text)) {
		t.Fatalf("%s holds %d bytes, and %q is another length", path, old.Size(), text)
	}
	// Made outside the checkout, so that no folder in it has a new time either.
	fresh := filepath.Join(t.TempDir(), "fresh")
	put(t, fresh, text)
	folder, err := os.Stat(filepath.Dir(path))
	if err != nil {
		t.Fatal(err)
	}
	if err := errors.Join(os.Chtimes(fresh, old.ModTime(), old.ModTime()), os.Rename(fresh, path),
		os.Chtimes(filepath.Dir(path), folder.ModTime(), folder.ModTime())); err != nil {
		t.Fatal(err)
	}
}

// Catches a file replaced by one of the same size and time passing for the file that was
// listed, and a check that reads through a link.
func TestTheStateMovesWhenOnlyTheContentDoes(t *testing.T) {
	t.Parallel()
	root, dir, repos := changedSession(t)
	api := repos["api"]
	outside := filepath.Join(t.TempDir(), "outside")
	put(t, outside, "one\n")
	if err := os.Symlink(outside, filepath.Join(api, "link")); err != nil {
		t.Fatal(err)
	}
	gitIn(t, api, "init", "-q", "nested")
	names := []string{"untracked", "folder/deep", "README.md", "staged", "nested/work", "nested/.git/note"}
	for _, name := range names {
		put(t, filepath.Join(api, name), "one\n")
	}
	gitIn(t, api, "add", "staged")
	put(t, filepath.Join(api, "staged"), "two\n")

	before := findChanges(t, root, dir)
	if len(before.Unchecked) != 0 {
		t.Fatalf("unchecked = %q", before.Unchecked)
	}
	for _, name := range names {
		swapIn(t, filepath.Join(api, name), "new\n")
		after := findChanges(t, root, dir)
		if after.State == before.State {
			t.Errorf("new content in %s left the state as it was", name)
		}
		before = after
	}
	put(t, outside, "another\n")
	if findChanges(t, root, dir).State != before.State {
		t.Fatal("a file outside the checkout counts as part of it")
	}
}

// Catches a file read through a folder that is now a link, which Clean up would not delete,
// and a folder that is gone passing for one that could not be read.
func TestAFolderReplacedByALinkIsNotReadThrough(t *testing.T) {
	t.Parallel()
	for name, inside := range map[string]bool{"to outside": false, "to inside": true} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			root, dir, repos := changedSession(t)
			api := repos["api"]
			put(t, filepath.Join(api, "folder", "deep", "work"), "one\n")
			put(t, filepath.Join(api, "folder", "work"), "one\n")
			put(t, filepath.Join(api, "flat", "work"), "one\n")
			put(t, filepath.Join(api, ".gitignore"), "ignored\n")
			gitIn(t, api, "add", ".")
			gitIn(t, api, "-c", "user.name=T", "-c", "user.email=t@example.test", "commit", "-qm", "files")
			target := t.TempDir()
			if inside {
				target = filepath.Join(api, "ignored")
			}
			works := []string{filepath.Join(target, "work"), filepath.Join(target, "deep", "work")}
			for _, work := range works {
				put(t, work, "one\n")
			}
			for _, name := range []string{"folder", "flat"} {
				if err := os.RemoveAll(filepath.Join(api, name)); err != nil {
					t.Fatal(err)
				}
			}
			if err := os.Symlink(target, filepath.Join(api, "folder")); err != nil {
				t.Fatal(err)
			}
			put(t, filepath.Join(api, "flat"), "one\n")

			// The way to the sessions may hold a link, as /tmp does on macOS.
			way := filepath.Join(t.TempDir(), "way")
			if err := os.Symlink(root, way); err != nil {
				t.Fatal(err)
			}
			root, dir = way, filepath.Join(way, filepath.Base(dir))
			found := findChanges(t, root, dir)
			want := map[string]FileState{"folder/work": FileDeleted, "folder/deep/work": FileDeleted, "folder": FileNew,
				"flat/work": FileDeleted, "flat": FileNew}
			if got := listed(found.Repos[0]); !maps.Equal(got, want) || len(found.Unchecked) != 0 {
				t.Fatalf("listed %q, unchecked %q", got, found.Unchecked)
			}
			for _, work := range works {
				swapIn(t, work, "new\n")
				if findChanges(t, root, dir).State != found.State {
					t.Fatalf("%s was read through the link", work)
				}
			}
		})
	}
}

// Catches a folder swapped for a link while it is being read leading the check elsewhere.
func TestAFolderSwappedDuringTheCheckIsNotReadThrough(t *testing.T) {
	t.Parallel()
	_, _, repos := changedSession(t)
	api := repos["api"]
	gitIn(t, api, "init", "-q", "nested")
	for _, name := range []string{"nested/folder/work", "nested/.git/folder/work", "new/folder/work"} {
		put(t, filepath.Join(api, name), "one\n")
	}
	entries, _, err := statusEntries(t.Context(), api)
	if err != nil {
		t.Fatal(err)
	}
	outside, aside, link := t.TempDir(), filepath.Join(t.TempDir(), "aside"), filepath.Join(t.TempDir(), "link")
	put(t, filepath.Join(outside, "work"), "one\n")
	if err := os.Symlink(outside, link); err != nil {
		t.Fatal(err)
	}
	stamp := time.Now().Add(-time.Hour)
	for _, parent := range []string{"nested", "nested/.git", "new"} {
		folder := filepath.Join(api, parent, "folder")
		still := func() error { return os.Chtimes(filepath.Dir(folder), stamp, stamp) }
		for after, swapped := 0, true; swapped; after++ {
			var prints []string
			for _, text := range []string{"one\n", "two\n"} {
				swapIn(t, filepath.Join(outside, "work"), text)
				if err := still(); err != nil {
					t.Fatal(err)
				}
				swapped = false
				ctx := &acting{Context: t.Context(), after: after, act: func() {
					swapped = true
					if err := errors.Join(os.Rename(folder, aside), os.Rename(link, folder), still()); err != nil {
						t.Error(err)
					}
				}}
				prints = append(prints, readEntries(ctx, api, entries).print)
				if swapped {
					if err := errors.Join(os.Rename(folder, link), os.Rename(aside, folder)); err != nil {
						t.Fatal(err)
					}
				}
			}
			if prints[0] != prints[1] {
				t.Fatalf("%s swapped after %d steps was read through the link", folder, after)
			}
		}
	}
}

// acting does something once it has been asked for its error some number of times, which
// the check does between its steps.
type acting struct {
	context.Context
	after int
	act   func()
}

func (a *acting) Err() error {
	if a.after--; a.after == -1 {
		a.act()
	}
	return nil
}

// Catches content that was not read passing as checked, a check that waits on a pipe, and
// one whose answer never settles, which no one could confirm.
func TestContentThatIsNotReadIsUnchecked(t *testing.T) {
	t.Parallel()
	sparse := func(t *testing.T, path string, size int64) {
		put(t, path, "")
		if err := os.Truncate(path, size); err != nil {
			t.Fatal(err)
		}
	}
	for name, tc := range map[string]struct {
		file    string
		make    func(t *testing.T, path string)
		checked bool
	}{
		"one huge file": {file: "huge", make: func(t *testing.T, path string) { sparse(t, path, 1<<40) }},
		"more than the limit together": {file: "b", make: func(t *testing.T, path string) {
			put(t, filepath.Join(filepath.Dir(path), "a"), "x")
			sparse(t, path, maxReadBytes)
		}},
		"a locked file": {file: "locked", make: func(t *testing.T, path string) {
			requirePermissionChecks(t)
			put(t, path, "x")
			if err := os.Chmod(path, 0); err != nil {
				t.Fatal(err)
			}
		}},
		"a pipe": {file: "nested/pipe", checked: true, make: func(t *testing.T, path string) {
			gitIn(t, filepath.Dir(filepath.Dir(path)), "init", "-q", "nested")
			if err := syscall.Mkfifo(path, 0o600); err != nil {
				t.Fatal(err)
			}
		}},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			root, dir, repos := changedSession(t)
			tc.make(t, filepath.Join(repos["api"], tc.file))
			put(t, filepath.Join(repos["api"], "z"), "one\n")
			found := findChanges(t, root, dir)
			if (len(found.Unchecked) == 0) != tc.checked {
				t.Fatalf("unchecked = %q", found.Unchecked)
			}
			files := listed(found.Repos[0])
			if files[tc.file] != FileNew || files["z"] != FileNew {
				t.Fatalf("listed %q", files)
			}
			if findChanges(t, root, dir).State != found.State {
				t.Fatal("looking twice gave two states")
			}
			swapIn(t, filepath.Join(repos["api"], "z"), "new\n")
			if findChanges(t, root, dir).State == found.State {
				t.Fatal("the files after it were not read")
			}
		})
	}
}

// Catches a check cut short by the clock giving another answer each time, which no one
// could confirm, or passing as whole.
func TestACheckThatRunsOutOfTimeGivesOneState(t *testing.T) {
	t.Parallel()
	_, _, repos := changedSession(t)
	api := repos["api"]
	put(t, filepath.Join(api, "a"), "one\n")
	put(t, filepath.Join(api, "b"), "one\n")
	entries, _, err := statusEntries(t.Context(), api)
	if err != nil {
		t.Fatal(err)
	}
	var states []string
	for looks := range 3 {
		found := readEntries(&expiring{Context: t.Context(), looks: looks}, api, entries)
		if !found.unread || len(found.files) != 2 {
			t.Fatalf("after %d looks: %+v", looks, found)
		}
		states = append(states, found.print)
	}
	if states[0] != states[1] || states[1] != states[2] {
		t.Fatalf("states = %q", states)
	}
}

// expiring runs out after it has been asked some number of times.
type expiring struct {
	context.Context
	looks int
}

func (e *expiring) Err() error {
	if e.looks--; e.looks < 0 {
		return context.DeadlineExceeded
	}
	return nil
}

// Catches one broken repository hiding the files in another, or passing as clean.
func TestARepositoryThatCannotBeReadIsNamedBesideTheOthersFiles(t *testing.T) {
	t.Parallel()
	for name, tc := range map[string]struct {
		breaks func(t *testing.T, web string)
		// kept is a file that still has to be listed.
		kept string
	}{
		"git data gone": {func(t *testing.T, web string) {
			put(t, filepath.Join(web, "lost.txt"), "x")
			if err := os.Remove(filepath.Join(web, ".git")); err != nil {
				t.Fatal(err)
			}
		}, ""},
		"a broken index": {func(t *testing.T, web string) {
			put(t, gitIn(t, web, "rev-parse", "--path-format=absolute", "--git-path", "index"), "not an index")
		}, ""},
		"too slow": {func(t *testing.T, web string) {
			gitIn(t, web, "config", "filter.slow.clean", "sleep 60")
			put(t, filepath.Join(web, ".gitattributes"), "README.md filter=slow\n")
			readme := filepath.Join(web, "README.md")
			body, err := os.ReadFile(readme)
			if err != nil {
				t.Fatal(err)
			}
			put(t, readme, strings.ToUpper(string(body)))
		}, ""},
		"a locked folder": {func(t *testing.T, web string) {
			requirePermissionChecks(t)
			put(t, filepath.Join(web, "seen.txt"), "x")
			put(t, filepath.Join(web, "locked", "unseen.txt"), "x")
			lockDir(t, filepath.Join(web, "locked"), 0)
		}, "seen.txt"},
	} {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			root, dir, repos := changedSession(t)
			// An enclosing repository must not answer for a checkout that lost its own.
			gitIn(t, root, "init", "-q")
			put(t, filepath.Join(repos["api"], "new.txt"), "x")
			sound := findChanges(t, root, dir)
			tc.breaks(t, repos["web"])

			ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
			defer cancel()
			found, err := FindChanges(ctx, root, dir)
			if slow := ctx.Err() != nil; slow != (name == "too slow") {
				t.Fatalf("ran out of time: %v", slow)
			}
			if err != nil {
				t.Fatal(err)
			}
			if !slices.Equal(found.Unchecked, []string{"org/web"}) || found.Clean() {
				t.Fatalf("unchecked = %q", found.Unchecked)
			}
			if found.State == sound.State {
				t.Fatal("the state does not cover what could not be read")
			}
			if len(found.Repos) == 0 || !maps.Equal(listed(found.Repos[0]), map[string]FileState{"new.txt": FileNew}) {
				t.Fatalf("the sound repository = %+v", found.Repos)
			}
			if tc.kept != "" && (len(found.Repos) != 2 || listed(found.Repos[1])[tc.kept] != FileNew) {
				t.Fatalf("the readable part = %+v", found.Repos)
			}
		})
	}
}

// Catches a long list sent whole, counted short, or fingerprinted only as far as it is shown.
func TestALongListIsCutButCountedAndFingerprintedWhole(t *testing.T) {
	t.Parallel()
	root, dir, repos := changedSession(t)
	last := ""
	for i := range maxListedFiles + 7 {
		last = filepath.Join(repos["api"], "many", fmt.Sprintf("%04d", i))
		put(t, last, "x")
	}
	found := findChanges(t, root, dir)
	if got := found.Repos[0]; len(got.Files) != maxListedFiles || got.Total != maxListedFiles+7 {
		t.Fatalf("listed %d of %d", len(got.Files), got.Total)
	}
	put(t, last, "longer")
	if findChanges(t, root, dir).State == found.State {
		t.Fatal("an edit past the end of the list went unnoticed")
	}
}

// Catches a check that reads another session's files, or follows a linked session folder.
func TestChangesAreOnlyThoseOfTheSessionAskedFor(t *testing.T) {
	t.Parallel()
	root, dir, repos := changedSession(t)
	put(t, filepath.Join(repos["api"], "new.txt"), "x")
	elsewhere := sessionsRoot(t)
	link := filepath.Join(elsewhere, filepath.Base(dir))
	if err := os.Symlink(dir, link); err != nil {
		t.Fatal(err)
	}
	if found := findChanges(t, elsewhere, link); !found.Clean() {
		t.Fatalf("a link takes nothing with it, but %+v was listed", found)
	}
	stray := filepath.Join(root, "stray")
	body, err := os.ReadFile(sessionpaths.Manifest(dir))
	if err != nil {
		t.Fatal(err)
	}
	put(t, sessionpaths.Manifest(stray), string(body))
	if _, err := FindChanges(t.Context(), root, stray); err == nil || !strings.Contains(err.Error(), "stray") {
		t.Fatalf("another session's manifest = %v", err)
	}
	if _, err := FindChanges(t.Context(), root, filepath.Join(root, "missing")); err == nil {
		t.Fatal("a session with no manifest was called clean")
	}
}
