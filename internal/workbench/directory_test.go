package workbench

import (
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
)

// socketLevels is a socket root of the test's own and the user's level below it.
func socketLevels(t *testing.T) (root, own string) {
	t.Helper()
	root = filepath.Join(shortSocketDir(t), "s")
	previous := SetSocketRootForTest(root)
	t.Cleanup(func() { SetSocketRootForTest(previous) })
	return root, filepath.Join(root, strconv.Itoa(os.Getuid()))
}

func makeDirectory(t *testing.T, path string, mode os.FileMode) {
	t.Helper()
	if err := os.MkdirAll(path, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.Chmod(path, mode); err != nil {
		t.Fatal(err)
	}
}

func modeOf(t *testing.T, path string) os.FileMode {
	t.Helper()
	info, err := os.Lstat(path)
	if err != nil {
		t.Fatal(err)
	}
	return info.Mode().Perm()
}

// Catches qrouton sending a launch into a directory another user could have
// filled, or refusing one that only qrouton made.
func TestSocketDirectoryRule(t *testing.T) {
	cases := []struct {
		name string
		// lay puts something at path before qrouton looks.
		lay     func(t *testing.T, path string)
		owner   int
		problem string
	}{
		{name: "absent", lay: func(*testing.T, string) {}},
		{name: "private", lay: func(t *testing.T, path string) { makeDirectory(t, path, 0o700) }},
		{name: "readable", lay: func(t *testing.T, path string) { makeDirectory(t, path, 0o755) }},
		{name: "group writable", lay: func(t *testing.T, path string) { makeDirectory(t, path, 0o770) }, problem: "mode 0770"},
		{name: "world writable", lay: func(t *testing.T, path string) { makeDirectory(t, path, 0o702) }, problem: "mode 0702"},
		{name: "file", lay: func(t *testing.T, path string) {
			if err := os.WriteFile(path, []byte("notes"), 0o600); err != nil {
				t.Fatal(err)
			}
		}, problem: directoryIsFile},
		{name: "symlink", lay: func(t *testing.T, path string) {
			if err := os.Symlink(t.TempDir(), path); err != nil {
				t.Fatal(err)
			}
		}, problem: directoryIsSymlink},
		{name: "another owner", lay: func(t *testing.T, path string) { makeDirectory(t, path, 0o755) },
			owner: os.Getuid() + 1, problem: "another account"},
	}
	for level, name := range []string{"root", "user"} {
		for _, c := range cases {
			t.Run(name+"/"+c.name, func(t *testing.T) {
				root, own := socketLevels(t)
				path := []string{root, own}[level]
				if level == 1 {
					makeDirectory(t, root, 0o700)
				}
				c.lay(t, path)
				if c.owner != 0 {
					actual := directoryOwner
					directoryOwner = func(info os.FileInfo) int {
						if info.Name() == filepath.Base(path) {
							return c.owner
						}
						return actual(info)
					}
					t.Cleanup(func() { directoryOwner = actual })
				}
				before, statErr := os.Lstat(path)

				dir, err := SocketDirectory()
				if c.problem == "" {
					if err != nil || dir != own || modeOf(t, root) != socketDirMode || modeOf(t, own) != socketDirMode {
						t.Fatalf("SocketDirectory = %q, %v, want both levels private", dir, err)
					}
					return
				}
				var refused *SocketDirectoryError
				if !errors.As(err, &refused) || !errors.Is(err, ErrSocketDirectoryUnsafe) || refused.Path != path ||
					!strings.Contains(refused.Problem, c.problem) || !strings.Contains(refused.Fix, path) {
					t.Fatalf("SocketDirectory = %q, %v, want %s refused as %q", dir, err, path, c.problem)
				}
				after, err := os.Lstat(path)
				if statErr != nil || err != nil || after.Mode() != before.Mode() || !os.SameFile(after, before) {
					t.Fatalf("a refused %s changed from %v to %v, %v", path, before, after, err)
				}
				if level == 0 && before.IsDir() {
					if _, err := os.Lstat(own); !errors.Is(err, os.ErrNotExist) {
						t.Fatalf("made %s inside a refused root: %v", own, err)
					}
				}
			})
		}
	}
}

// Catches an upgrade refusing the directory an older qrouton made for itself.
func TestSocketDirectoryAcceptsOneAnOlderBuildMade(t *testing.T) {
	_, own := socketLevels(t)
	if err := os.MkdirAll(own, 0o700); err != nil {
		t.Fatal(err)
	}
	if dir, err := SocketDirectory(); err != nil || dir != own {
		t.Fatalf("SocketDirectory = %q, %v", dir, err)
	}
}

// Catches any way to the endpoint that skips the rule.
func TestSocketDirectoryGuardsEveryWayIn(t *testing.T) {
	root, _ := socketLevels(t)
	socket, err := NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	listenAt(t, socket)
	if err := Publish(socket); err != nil {
		t.Fatal(err)
	}
	makeDirectory(t, root, 0o770)
	if d := Discover(); d != (Discovery{}) {
		t.Errorf("Discover found %+v in a refused directory", d)
	}
	if Published(socket) {
		t.Error("a socket in a refused directory counts as published")
	}
	ran := func() error { t.Error("ran under a lock in a refused directory"); return nil }
	for name, call := range map[string]func() error{
		"NewSocketPath":         func() error { _, err := NewSocketPath(); return err },
		"Publish":               func() error { return Publish(socket) },
		"Restore":               func() error { return Restore(socket) },
		"WithLaunchLock":        func() error { return WithLaunchLock(ran) },
		"WithLaunchLockContext": func() error { return WithLaunchLockContext(t.Context(), ran) },
	} {
		if err := call(); !errors.Is(err, ErrSocketDirectoryUnsafe) {
			t.Errorf("%s = %v, want the directory refused", name, err)
		}
	}
	makeDirectory(t, root, 0o700)
	if d := Discover(); d.Socket != socket {
		t.Fatalf("after the fix Discover found %+v, want %s", d, socket)
	}
}

// Catches Restore failing, or making a directory open to others, once a cleaner
// has deleted both levels.
func TestSocketDirectoryAndDescriptorComeBackAfterACleaner(t *testing.T) {
	root, _ := socketLevels(t)
	socket, err := NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	if err := Publish(socket); err != nil {
		t.Fatal(err)
	}
	if err := os.RemoveAll(root); err != nil {
		t.Fatal(err)
	}
	if err := Restore(socket); err != nil {
		t.Fatal(err)
	}
	if modeOf(t, root) != socketDirMode || modeOf(t, filepath.Dir(socket)) != socketDirMode {
		t.Fatal("the directory came back open to others")
	}
	if found, _, ok := readDescriptor(filepath.Dir(socket)); !ok || found.Socket != socket {
		t.Fatalf("the descriptor came back as %+v, %v", found, ok)
	}
}

// Catches advice that cuts a running daemon off from every window and launch,
// whoever's it is.
func TestSocketDirectoryAdviceSparesARunningDaemon(t *testing.T) {
	root, own := socketLevels(t)
	socket, err := NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	listenAt(t, socket)
	if err := Publish(socket); err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{root, own} {
		makeDirectory(t, path, 0o770)
		_, err := SocketDirectory()
		var refused *SocketDirectoryError
		if !errors.As(err, &refused) {
			t.Fatalf("a writable %s = %v", path, err)
		}
		if path == own && !strings.Contains(refused.Fix, "! -user") {
			t.Fatalf("%s leaves what others put there", refused.Fix)
		}
		if out, err := exec.Command("/bin/sh", "-c", refused.Fix).CombinedOutput(); err != nil {
			t.Fatalf("%s: %v\n%s", refused.Fix, err, out)
		}
		if d := Discover(); d.Socket != socket {
			t.Fatalf("after %s, the running daemon is %+v", refused.Fix, d)
		}
	}

	actual := directoryOwner
	t.Cleanup(func() { directoryOwner = actual })
	directoryOwner = func(os.FileInfo) int { return os.Getuid() + 1 }
	_, err = SocketDirectory()
	var refused *SocketDirectoryError
	if !errors.As(err, &refused) || strings.Contains(err.Error(), "sudo") || !strings.Contains(refused.Fix, "run qrouton possess stop && rm -r ") {
		t.Fatalf("another account's directory = %v", err)
	}
}

// Catches advice that closes or clears the directory over another account's
// running daemon, where both had been sharing it.
func TestSocketDirectoryAdviceSparesADaemonBesideThisOne(t *testing.T) {
	root, _ := socketLevels(t)
	makeDirectory(t, filepath.Join(root, "other"), 0o700)
	makeDirectory(t, root, 0o777)
	actual := directoryOwner
	t.Cleanup(func() { directoryOwner = actual })
	directoryOwner = func(info os.FileInfo) int {
		if info.Name() == "other" {
			return os.Getuid() + 1
		}
		return actual(info)
	}
	_, err := SocketDirectory()
	var refused *SocketDirectoryError
	if !errors.As(err, &refused) || refused.Path != root {
		t.Fatalf("a shared directory = %v", err)
	}
	if !strings.HasPrefix(refused.Fix, "have ") || !strings.Contains(refused.Fix, "stop their qrouton daemon, then") || strings.Contains(refused.Fix, "rm ") {
		t.Fatalf("the advice is %q", refused.Fix)
	}
}
