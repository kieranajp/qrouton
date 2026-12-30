package session

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

func TestDirtyWorktreesAndDelete(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	seed := filepath.Join(root, "seed")
	mirror := mirrorPath(root, "acme", "api")
	worktree := filepath.Join(root, "checkout", "src", "api")
	runGitTest(t, "init", "-b", "main", seed)
	runGitTest(t, "-C", seed, "config", "user.name", "Qrouton Test")
	runGitTest(t, "-C", seed, "config", "user.email", "qrouton@example.test")
	if err := os.WriteFile(filepath.Join(seed, "README.md"), []byte("seed\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	runGitTest(t, "-C", seed, "add", "README.md")
	runGitTest(t, "-C", seed, "commit", "-m", "seed")
	if err := os.MkdirAll(filepath.Dir(mirror), 0o755); err != nil {
		t.Fatal(err)
	}
	runGitTest(t, "clone", "--bare", seed, mirror)
	if err := os.MkdirAll(filepath.Dir(worktree), 0o755); err != nil {
		t.Fatal(err)
	}
	runGitTest(t, "-C", mirror, "worktree", "add", worktree, "main")
	if err := os.WriteFile(filepath.Join(worktree, "dirty.txt"), []byte("untracked\n"), 0o644); err != nil {
		t.Fatal(err)
	}

	m := Manifest{Slug: "checkout", Repos: []ManifestRepo{{Org: "acme", Name: "api", WorktreePath: filepath.Join("src", "api")}}}
	dirty, err := DirtyWorktrees(root, m)
	if err != nil || len(dirty) != 1 || dirty[0] != "acme/api" {
		t.Fatalf("dirty worktrees = %v, %v", dirty, err)
	}
	if err := Delete(root, m); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(root, "checkout")); !os.IsNotExist(err) {
		t.Fatalf("session still exists after delete: %v", err)
	}
	if _, err := os.Stat(mirror); err != nil {
		t.Fatalf("shared mirror should remain: %v", err)
	}
}

func TestDeleteContinuesWhenWorktreeMetadataIsBroken(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	dir := filepath.Join(root, "checkout")
	worktree := filepath.Join(dir, "src", "api")
	if err := os.MkdirAll(worktree, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(worktree, ".git"), []byte("gitdir: "+filepath.Join(root, ".mirrors", "acme", "api.git", "worktrees", "api")+"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(worktree, "unreadable-by-git.txt"), []byte("stale checkout\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	m := Manifest{Slug: "checkout", Repos: []ManifestRepo{{Org: "acme", Name: "api", WorktreePath: filepath.Join("src", "api")}}}

	dirty, err := DirtyWorktrees(root, m)
	if err != nil || len(dirty) != 0 {
		t.Fatalf("broken worktree dirty check = %v, %v", dirty, err)
	}
	if err := Delete(root, m); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(dir); !os.IsNotExist(err) {
		t.Fatalf("session still exists after fallback delete: %v", err)
	}
}

// The manifest lands last, so a directory without one is a session still being
// assembled or one whose row has outlived it. Either way there is nothing to
// resume.
func TestResumableNamesOnlyADirectoryHoldingAManifest(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	half := filepath.Join(root, "octopus")
	if err := os.MkdirAll(half, 0o755); err != nil {
		t.Fatal(err)
	}
	if got := Resumable(root, "octopus"); got != "" {
		t.Fatalf("a directory with no manifest resumed as %q", got)
	}
	if err := WriteManifest(half, Manifest{Slug: "octopus", Mode: ModeAssistant}); err != nil {
		t.Fatal(err)
	}
	if got := Resumable(root, "octopus"); got != half {
		t.Fatalf("Resumable = %q, want %q", got, half)
	}
	for _, tc := range [][2]string{{"", "octopus"}, {root, ""}, {root, "never-existed"}} {
		if got := Resumable(tc[0], tc[1]); got != "" {
			t.Fatalf("Resumable(%q, %q) = %q, want nothing", tc[0], tc[1], got)
		}
	}
}

// Remove resolves its target from the manifest, so a directory holding another
// session's manifest would take that session's worktrees.
func TestRemoveRefusesADirectoryHoldingAnotherSessionsManifest(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	kraken := filepath.Join(root, "kraken")
	stray := filepath.Join(root, "webhook")
	for _, dir := range []string{kraken, stray} {
		if err := os.MkdirAll(dir, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	for _, dir := range []string{kraken, stray} {
		if err := WriteManifest(dir, Manifest{Slug: "kraken", Mode: ModeAssistant}); err != nil {
			t.Fatal(err)
		}
	}

	err := Remove(root, stray)
	if err == nil {
		t.Fatal("a directory holding another session's manifest was removed anyway")
	}
	for _, name := range []string{"webhook", "kraken"} {
		if !strings.Contains(err.Error(), name) {
			t.Fatalf("refusal %q names neither the directory asked for nor the one its manifest claims", err)
		}
	}
	for _, dir := range []string{kraken, stray} {
		if _, err := os.Stat(dir); err != nil {
			t.Fatalf("%s was removed by the refused cleanup: %v", dir, err)
		}
	}

	if err := Remove(root, kraken); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(kraken); !os.IsNotExist(err) {
		t.Fatal("the session naming its own directory survived its removal")
	}
}

// Uncommitted reads the session's own manifest, so a directory with none is a
// refusal rather than a clean answer.
func TestUncommittedRefusesADirectoryWithNoManifest(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	dir := filepath.Join(root, "octopus")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if _, err := Uncommitted(root, dir); err == nil {
		t.Fatal("a directory with no manifest reported its repositories clean")
	}
	if err := WriteManifest(dir, Manifest{Slug: "octopus", Mode: ModeAssistant}); err != nil {
		t.Fatal(err)
	}
	dirty, err := Uncommitted(root, dir)
	if err != nil || len(dirty) != 0 {
		t.Fatalf("a session holding no repositories = %v, %v", dirty, err)
	}
}

func runGitTest(t *testing.T, args ...string) {
	t.Helper()
	if out, err := exec.Command("git", args...).CombinedOutput(); err != nil {
		t.Fatalf("git %v: %v\n%s", args, err, out)
	}
}

func TestOutlivedCheckoutRecognisesEachGitVersionsMessage(t *testing.T) {
	t.Parallel()
	for _, output := range []string{
		"fatal: not a git repository: /tmp/checkout/src/api/../.mirrors/acme/api.git/worktrees/api\n",
		"fatal: gitfile does not point to a valid repository: /tmp/checkout/src/api/.git\n",
	} {
		if !outlivedCheckout(output) {
			t.Errorf("outlivedCheckout(%q) = false", output)
		}
	}
	if outlivedCheckout("fatal: detected dubious ownership in repository at '/tmp/checkout/src/api'\n") {
		t.Error("dubious ownership read as an outlived checkout")
	}
}

func TestDeleteLeavesADirectoryOutsideTheSessionAlone(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	victim := filepath.Join(root, "victim")
	if err := os.MkdirAll(filepath.Join(root, "s"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(victim, 0o755); err != nil {
		t.Fatal(err)
	}
	m := Manifest{Slug: "s", Repos: []ManifestRepo{{Org: "acme", Name: "api", WorktreePath: "../victim"}}}
	if err := Delete(root, m); !errors.Is(err, ErrCheckoutOutsideSrc) {
		t.Fatalf("Delete = %v, want ErrCheckoutOutsideSrc", err)
	}
	if _, err := os.Stat(victim); err != nil {
		t.Fatalf("a directory outside the session was removed: %v", err)
	}
}

func requirePermissionChecks(t *testing.T) {
	t.Helper()
	if os.Geteuid() == 0 {
		t.Skip("root ignores directory permissions")
	}
}

func lockedTree(t *testing.T, mode fs.FileMode, elems ...string) string {
	t.Helper()
	dir := filepath.Join(elems...)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "file.txt"), []byte("kept\n"), 0o444); err != nil {
		t.Fatal(err)
	}
	lockDir(t, dir, mode)
	return dir
}

func lockDir(t *testing.T, dir string, mode fs.FileMode) {
	t.Helper()
	t.Cleanup(func() { _ = os.Chmod(dir, 0o755) })
	if err := os.Chmod(dir, mode); err != nil {
		t.Fatal(err)
	}
}

func createdSession(t *testing.T, repos ...RepoSelection) (string, Manifest) {
	t.Helper()
	root := sessionsRoot(t)
	dir, err := Create(t.Context(), &config.Config{Root: root},
		CreateRequest{Name: "cleanup-4f3a", Prefix: "feat", Mode: ModeAssistant, Repos: repos}, nil)
	if err != nil {
		t.Fatal(err)
	}
	return root, loadManifest(t, dir)
}

func requireGone(t *testing.T, path string) {
	t.Helper()
	if _, err := os.Lstat(path); !os.IsNotExist(err) {
		t.Fatalf("%s survived cleanup: %v", path, err)
	}
}

// Git gives up on a read-only directory, which must not stop the cleanup.
func TestDeleteRemovesReadOnlyDirectoriesInAWorktree(t *testing.T) {
	t.Parallel()
	requirePermissionChecks(t)
	requireGit(t)
	root, m := createdSession(t, selection(t, "api", RepoRoleEditing))
	dir := filepath.Join(root, m.Slug)
	worktree := m.Repos[0].Dir(dir)
	mirror := mirrorPath(root, m.Repos[0].Org, m.Repos[0].Name)
	if !strings.Contains(gitIn(t, mirror, "worktree", "list"), worktree) {
		t.Fatal("the worktree is not registered before cleanup")
	}
	lockedTree(t, 0o555, worktree, "modcache", "module")

	if err := Delete(root, m); err != nil {
		t.Fatal(err)
	}
	requireGone(t, dir)
	if list := gitIn(t, mirror, "worktree", "list"); strings.Contains(list, worktree) {
		t.Fatalf("the mirror still lists the removed worktree:\n%s", list)
	}
}

// Scratch work holding read-only or unreadable directories must not block cleanup.
func TestDeleteRemovesReadOnlyDirectoriesOutsideWorktrees(t *testing.T) {
	t.Parallel()
	requirePermissionChecks(t)
	root, m := createdSession(t)
	dir := filepath.Join(root, m.Slug)
	scratch := filepath.Join(sessionpaths.Dir(dir), "scratch")
	lockedTree(t, 0o000, scratch, "copy", "unreadable")
	lockedTree(t, 0o555, scratch, "copy", "outer", "inner")
	lockDir(t, filepath.Join(scratch, "copy", "outer"), 0o555)
	lockDir(t, filepath.Join(scratch, "copy"), 0o555)

	if err := Delete(root, m); err != nil {
		t.Fatal(err)
	}
	requireGone(t, dir)
}

// Unlocking a session must not change the mode or contents of a link's target.
func TestDeleteChangesNothingBehindASymlink(t *testing.T) {
	t.Parallel()
	requirePermissionChecks(t)
	root, m := createdSession(t)
	dir := filepath.Join(root, m.Slug)
	thoughts, err := filepath.EvalSymlinks(sessionpaths.ThoughtsLink(dir))
	if err != nil {
		t.Fatal(err)
	}
	outside := lockedTree(t, 0o555, t.TempDir(), "outside")
	documents := lockedTree(t, 0o555, thoughts, "shared", "research")
	lockDir(t, thoughts, 0o555)

	scratch := filepath.Join(sessionpaths.Dir(dir), "scratch", "copy")
	if err := os.MkdirAll(scratch, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(scratch, "link")); err != nil {
		t.Fatal(err)
	}
	lockDir(t, scratch, 0o555)

	if err := Delete(root, m); err != nil {
		t.Fatal(err)
	}
	requireGone(t, dir)
	for _, target := range []string{outside, documents, thoughts} {
		info, err := os.Stat(target)
		if err != nil {
			t.Fatal(err)
		}
		if info.Mode().Perm() != 0o555 {
			t.Errorf("%s mode = %v, want 0555", target, info.Mode().Perm())
		}
	}
	for _, target := range []string{outside, documents} {
		if body, err := os.ReadFile(filepath.Join(target, "file.txt")); err != nil || string(body) != "kept\n" {
			t.Errorf("%s contents = %q, %v", target, body, err)
		}
	}
}

// A src replaced by a link must not lead cleanup, or its fallback, outside.
func TestDeleteRefusesACheckoutReachedThroughALinkedSrc(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	dir := filepath.Join(root, "checkout")
	outside := filepath.Join(root, "elsewhere")
	victim := filepath.Join(outside, "api", "keep.txt")
	for _, d := range []string{dir, filepath.Dir(victim)} {
		if err := os.MkdirAll(d, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	if err := os.WriteFile(victim, []byte("kept\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, sessionpaths.Src(dir)); err != nil {
		t.Fatal(err)
	}
	m := Manifest{Slug: "checkout", Mode: ModeAssistant,
		Repos: []ManifestRepo{{Org: "acme", Name: "api", WorktreePath: filepath.Join("src", "api")}}}
	if err := WriteManifest(dir, m); err != nil {
		t.Fatal(err)
	}

	if err := Delete(root, m); !errors.Is(err, ErrLinkedCheckout) {
		t.Errorf("Delete = %v, want ErrLinkedCheckout", err)
	}
	if err := removeInSession(dir, m.Repos[0].WorktreePath); err == nil {
		t.Error("the fallback followed a linked src out of the session")
	}
	if _, err := os.Stat(victim); err != nil {
		t.Errorf("cleanup reached outside the session: %v", err)
	}
	if _, err := os.Stat(sessionpaths.Manifest(dir)); err != nil {
		t.Errorf("the refused cleanup lost the manifest: %v", err)
	}
}

// Git resolves a link to the worktree it registered, so cleaning up one session
// would delete another's uncommitted work. The intact repo comes first, so a
// refusal that arrives late has already deleted something.
func TestDeleteRefusesALinkToAnotherSessionsWorktree(t *testing.T) {
	t.Parallel()
	requireGit(t)
	for _, linked := range []string{"src", filepath.Join("src", "web")} {
		t.Run(linked, func(t *testing.T) {
			root := sessionsRoot(t)
			cfg := &config.Config{Root: root}
			repos := []RepoSelection{selection(t, "api", RepoRoleEditing), selection(t, "web", RepoRoleEditing)}
			create := func(name string) string {
				t.Helper()
				dir, err := Create(t.Context(), cfg, CreateRequest{Name: name, Prefix: "feat", Mode: ModeAssistant, Repos: repos}, nil)
				if err != nil {
					t.Fatal(err)
				}
				return dir
			}
			victim, offender := create("victim-1a2b"), create("offender-3c4d")
			work := filepath.Join(victim, "src", "web", "uncommitted.txt")
			if err := os.WriteFile(work, []byte("precious\n"), 0o644); err != nil {
				t.Fatal(err)
			}
			// With the offender's own registration gone, git can only match the victim's.
			for _, repo := range loadManifest(t, offender).Repos {
				if strings.HasPrefix(repo.WorktreePath, linked) {
					gitIn(t, mirrorPath(root, repo.Org, repo.Name), "worktree", "remove", "--force", repo.Dir(offender))
				}
			}
			if err := os.RemoveAll(filepath.Join(offender, linked)); err != nil {
				t.Fatal(err)
			}
			if err := os.Symlink(filepath.Join(victim, linked), filepath.Join(offender, linked)); err != nil {
				t.Fatal(err)
			}

			if err := Remove(root, offender); !errors.Is(err, ErrLinkedCheckout) {
				t.Errorf("Remove = %v, want ErrLinkedCheckout", err)
			}
			if body, err := os.ReadFile(work); err != nil || string(body) != "precious\n" {
				t.Errorf("the other session's work = %q, %v", body, err)
			}
			for _, repo := range loadManifest(t, victim).Repos {
				list := gitIn(t, mirrorPath(root, repo.Org, repo.Name), "worktree", "list")
				if !strings.Contains(list, repo.Dir(victim)) {
					t.Errorf("the mirror lost the other session's %s worktree:\n%s", repo.Name, list)
				}
			}
			if linked != "src" {
				if _, err := os.Stat(filepath.Join(offender, "src", "api", "README.md")); err != nil {
					t.Errorf("the refusal came after a deletion: %v", err)
				}
			}
			if listed, err := Scan(root); err != nil || len(listed) != 2 {
				t.Errorf("sessions after the refusal = %v, %v", listed, err)
			}

			if err := os.Remove(filepath.Join(offender, linked)); err != nil {
				t.Fatal(err)
			}
			if err := Remove(root, offender); err != nil {
				t.Fatalf("cleanup after removing the link: %v", err)
			}
			requireGone(t, offender)
			if _, err := os.Stat(work); err != nil {
				t.Errorf("the retry reached the other session: %v", err)
			}
		})
	}
}

// A session folder that is a link points at someone else's session. Catches a
// cleanup that empties the target, through git or through the fallback.
func TestDeleteRemovesOnlyALinkedSessionFolder(t *testing.T) {
	t.Parallel()
	requireGit(t)
	for name, shareMirrors := range map[string]bool{"own mirrors": false, "shared mirrors": true} {
		t.Run(name, func(t *testing.T) {
			targetRoot, m := createdSession(t, selection(t, "api", RepoRoleEditing), selection(t, "web", RepoRoleEditing))
			target := filepath.Join(targetRoot, m.Slug)
			root := sessionsRoot(t)
			if shareMirrors {
				if err := os.Symlink(filepath.Join(targetRoot, ".mirrors"), filepath.Join(root, ".mirrors")); err != nil {
					t.Fatal(err)
				}
			}
			work := filepath.Join(m.Repos[1].Dir(target), "uncommitted.txt")
			if err := os.WriteFile(work, []byte("precious\n"), 0o644); err != nil {
				t.Fatal(err)
			}
			manifest, err := os.ReadFile(sessionpaths.Manifest(target))
			if err != nil {
				t.Fatal(err)
			}
			link := filepath.Join(root, m.Slug)
			if err := os.Symlink(target, link); err != nil {
				t.Fatal(err)
			}

			if dirty, err := Uncommitted(root, link); err != nil || len(dirty) != 0 {
				t.Errorf("Uncommitted = %v, %v; removing a link takes no changes", dirty, err)
			}
			if err := Remove(root, link); err != nil {
				t.Fatal(err)
			}
			requireGone(t, link)
			if body, err := os.ReadFile(work); err != nil || string(body) != "precious\n" {
				t.Errorf("the target's work = %q, %v", body, err)
			}
			if after, err := os.ReadFile(sessionpaths.Manifest(target)); err != nil || string(after) != string(manifest) {
				t.Errorf("the target's manifest changed: %v", err)
			}
			for _, repo := range m.Repos {
				if _, err := os.Stat(filepath.Join(repo.Dir(target), "README.md")); err != nil {
					t.Errorf("the target lost its %s checkout: %v", repo.Name, err)
				}
				list := gitIn(t, mirrorPath(targetRoot, repo.Org, repo.Name), "worktree", "list")
				if !strings.Contains(list, repo.Dir(target)) {
					t.Errorf("the mirror lost the target's %s worktree:\n%s", repo.Name, list)
				}
			}
			if dirty, err := Uncommitted(targetRoot, target); err != nil || len(dirty) != 1 {
				t.Errorf("the target's own uncommitted work = %v, %v", dirty, err)
			}
		})
	}
}

// A locked folder can hide a link. Catches a cleanup that deletes first and finds
// out later, or that changes permissions in a session it then refuses.
func TestDeleteRefusesACheckoutHiddenByALockedFolder(t *testing.T) {
	t.Parallel()
	requirePermissionChecks(t)
	api, web := filepath.Join("src", "api"), filepath.Join("src", "web")
	nested := filepath.Join("src", "group", "web")
	for name, tc := range map[string]struct {
		locked string
		paths  []string
	}{
		"src":                      {"src", []string{api, web}},
		"only a later repo's path": {filepath.Join("src", "group"), []string{api, nested}},
	} {
		t.Run(name, func(t *testing.T) {
			root := t.TempDir()
			dir := filepath.Join(root, "checkout")
			m := Manifest{Slug: "checkout", Mode: ModeAssistant}
			for _, path := range tc.paths {
				lockedTree(t, 0o755, dir, path)
				m.Repos = append(m.Repos, ManifestRepo{Org: "acme", Name: filepath.Base(path), WorktreePath: path})
			}
			if err := WriteManifest(dir, m); err != nil {
				t.Fatal(err)
			}
			unrelated := lockedTree(t, 0o555, sessionpaths.Dir(dir), "unrelated")
			locked := filepath.Join(dir, tc.locked)
			lockDir(t, locked, 0o000)

			err := Delete(root, m)
			advice := fmt.Sprintf("chmod u+rwx on %q", locked)
			if !errors.Is(err, ErrHiddenCheckout) || !errors.Is(err, fs.ErrPermission) || !strings.Contains(err.Error(), advice) {
				t.Errorf("Delete = %v, want ErrHiddenCheckout advising %s", err, advice)
			}
			for path, want := range map[string]fs.FileMode{unrelated: 0o555, locked: 0} {
				info, err := os.Stat(path)
				if err != nil {
					t.Fatal(err)
				}
				if info.Mode().Perm() != want {
					t.Errorf("%s mode = %v, want %v", path, info.Mode().Perm(), want)
				}
			}
			if listed, err := Scan(root); err != nil || len(listed) != 1 {
				t.Errorf("sessions after the refusal = %v, %v", listed, err)
			}
			if err := os.Chmod(locked, 0o755); err != nil {
				t.Fatal(err)
			}
			for _, path := range tc.paths {
				if _, err := os.Stat(filepath.Join(dir, path, "file.txt")); err != nil {
					t.Errorf("the refused cleanup deleted from %s: %v", path, err)
				}
			}
			if err := Delete(root, m); err != nil {
				t.Fatalf("cleanup after fixing the permissions: %v", err)
			}
			requireGone(t, dir)
		})
	}
}

// A read-only src can still be searched, so refusing it would strand a session
// that cleanup can remove.
func TestDeleteRemovesASessionWithAReadOnlySrc(t *testing.T) {
	t.Parallel()
	requirePermissionChecks(t)
	requireGit(t)
	root, m := createdSession(t, selection(t, "api", RepoRoleEditing), selection(t, "web", RepoRoleEditing))
	dir := filepath.Join(root, m.Slug)
	lockDir(t, sessionpaths.Src(dir), 0o555)
	if err := Delete(root, m); err != nil {
		t.Fatal(err)
	}
	requireGone(t, dir)
}

// The guard must not strand sessions cleanup has always accepted: a checkout
// that is gone, a link to nothing, no recorded path, or a linked sessions root.
func TestDeleteStillAcceptsSessionsWithNothingToFollow(t *testing.T) {
	t.Parallel()
	src := filepath.Join("src", "api")
	for name, tc := range map[string]struct {
		path    string
		arrange func(t *testing.T, dir string)
	}{
		"missing checkout": {src, func(*testing.T, string) {}},
		"dangling src": {src, func(t *testing.T, dir string) {
			if err := os.Symlink(filepath.Join(dir, "nowhere"), sessionpaths.Src(dir)); err != nil {
				t.Fatal(err)
			}
		}},
		"no recorded path": {"", func(*testing.T, string) {}},
		"real checkout": {src, func(t *testing.T, dir string) {
			if err := os.MkdirAll(filepath.Join(dir, src), 0o755); err != nil {
				t.Fatal(err)
			}
		}},
	} {
		t.Run(name, func(t *testing.T) {
			real := sessionsRoot(t)
			root := filepath.Join(t.TempDir(), "linked-root")
			if err := os.Symlink(real, root); err != nil {
				t.Fatal(err)
			}
			dir := filepath.Join(root, "checkout")
			if err := os.Mkdir(dir, 0o755); err != nil {
				t.Fatal(err)
			}
			m := Manifest{Slug: "checkout", Mode: ModeAssistant,
				Repos: []ManifestRepo{{Org: "acme", Name: "api", WorktreePath: tc.path}}}
			if err := WriteManifest(dir, m); err != nil {
				t.Fatal(err)
			}
			tc.arrange(t, dir)
			if err := Remove(root, dir); err != nil {
				t.Fatal(err)
			}
			requireGone(t, dir)
		})
	}
}

// Losing the manifest before a failure would leave remains nobody can retry.
func TestAFailedCleanupKeepsTheSessionListed(t *testing.T) {
	t.Parallel()
	root, m := createdSession(t)
	dir := filepath.Join(root, m.Slug)
	if err := os.MkdirAll(sessionpaths.Dir(dir), 0o755); err != nil {
		t.Fatal(err)
	}
	stuck := errors.New("stuck")
	err := removeSessionDir(dir, func(rel string) error {
		if rel == sessionpaths.DirName {
			return stuck
		}
		return removeInSession(dir, rel)
	})
	if !errors.Is(err, stuck) {
		t.Fatalf("removeSessionDir = %v, want the failure", err)
	}
	requireGone(t, sessionpaths.ThoughtsLink(dir))

	listed, err := Scan(root)
	if err != nil || len(listed) != 1 || listed[0].Slug != m.Slug {
		t.Fatalf("sessions after a failed cleanup = %v, %v", listed, err)
	}
	if err := Delete(root, listed[0]); err != nil {
		t.Fatal(err)
	}
	requireGone(t, dir)
}
