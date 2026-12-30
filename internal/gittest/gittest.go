// Package gittest builds the throwaway repositories qrouton's tests assemble
// sessions from.
//
// Not a _test.go file, so the packages under test can import it.
package gittest

import (
	"encoding/json"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"sort"
	"strconv"
	"strings"
	"sync"
	"testing"
)

// identity is the committer every test repository commits as. Passed per
// invocation rather than written into a config, so a repository built here
// commits the same way whatever the machine's global git config says — and
// gpgsign off, or a developer with a signing key cannot run the suite.
var identity = []string{
	"-c", "user.name=qrouton test",
	"-c", "user.email=test@qrouton.invalid",
	"-c", "commit.gpgsign=false",
}

var (
	templateMu   sync.Mutex
	templateRoot string
	templates    = map[string]string{}
)

func Run(t *testing.T, dir string, args ...string) {
	t.Helper()
	if out, err := run(dir, args...); err != nil {
		t.Fatalf("git %v: %v\n%s", args, err, out)
	}
}

func run(dir string, args ...string) (string, error) {
	cmd := exec.Command("git", append(append([]string(nil), identity...), args...)...)
	cmd.Dir = dir
	out, err := cmd.CombinedOutput()
	return string(out), err
}

func output(t *testing.T, dir string, args ...string) string {
	t.Helper()
	out, err := run(dir, args...)
	if err != nil {
		t.Fatalf("git %v: %v\n%s", args, err, out)
	}
	return strings.TrimSpace(out)
}

type options struct {
	files       map[string][]string
	message     string
	fileURL     bool
	branch      string
	branchLines []string
}

type Option func(*options)

func WithFile(name string, lines ...string) Option {
	return func(o *options) { o.files[name] = lines }
}

func WithMessage(message string) Option {
	return func(o *options) { o.message = message }
}

// WithBranch adds a second branch carrying a commit of its own, so a test can
// tell which branch a worktree was cut from. Leaves main checked out.
func WithBranch(name string, lines ...string) Option {
	return func(o *options) { o.branch = name; o.branchLines = lines }
}

// AsFileURL answers a file:// URL rather than a path, so cloning it is a real
// transfer over a transport instead of a local shortcut.
func AsFileURL() Option {
	return func(o *options) { o.fileURL = true }
}

type templateSpec struct {
	Kind        string
	Message     string
	Branch      string
	BranchLines []string
	Files       []templateFile
}

type templateFile struct {
	Name  string
	Lines []string
}

func templateDir(t *testing.T, kind string, o options, build func(dir string)) string {
	t.Helper()
	names := make([]string, 0, len(o.files))
	for name := range o.files {
		names = append(names, name)
	}
	sort.Strings(names)
	files := make([]templateFile, len(names))
	for i, name := range names {
		files[i] = templateFile{Name: name, Lines: o.files[name]}
	}
	raw, err := json.Marshal(templateSpec{
		Kind:        kind,
		Message:     o.message,
		Branch:      o.branch,
		BranchLines: o.branchLines,
		Files:       files,
	})
	if err != nil {
		t.Fatal(err)
	}
	key := string(raw)

	templateMu.Lock()
	defer templateMu.Unlock()
	if dir, ok := templates[key]; ok {
		return dir
	}
	if templateRoot == "" {
		root, err := os.MkdirTemp("", "qrouton-gittest-*")
		if err != nil {
			t.Fatal(err)
		}
		templateRoot = root
	}
	dir := filepath.Join(templateRoot, strconv.Itoa(len(templates)))
	build(dir)
	templates[key] = dir
	return dir
}

func copyTree(src, dst string) error {
	return filepath.WalkDir(src, func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		rel, err := filepath.Rel(src, path)
		if err != nil {
			return err
		}
		target := filepath.Join(dst, rel)
		if d.IsDir() {
			return os.MkdirAll(target, 0o755)
		}
		if d.Type()&os.ModeSymlink != 0 {
			link, err := os.Readlink(path)
			if err != nil {
				return err
			}
			return os.Symlink(link, target)
		}
		info, err := d.Info()
		if err != nil {
			return err
		}
		data, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		mode := fs.FileMode(0o644)
		if info.Mode()&0o111 != 0 {
			mode = 0o755
		}
		return os.WriteFile(target, data, mode)
	})
}

// Origin is a repository a session can mirror from: one commit on main, in a
// directory of its own under the test's temporary root. With no options the
// commit is empty, which is all a test needs to clone and branch.
func Origin(t *testing.T, name string, opts ...Option) string {
	t.Helper()
	o := options{files: map[string][]string{}, message: "initial"}
	for _, apply := range opts {
		apply(&o)
	}
	tmpl := templateDir(t, "origin", o, func(dir string) {
		Run(t, "", "init", "-b", "main", dir)
		if len(o.files) == 0 {
			Run(t, dir, "commit", "--allow-empty", "-m", o.message)
		} else {
			for file, lines := range o.files {
				WriteFile(t, dir, file, lines...)
			}
			Run(t, dir, "add", ".")
			Run(t, dir, "commit", "-m", o.message)
		}
		if o.branch != "" {
			Run(t, dir, "checkout", "-b", o.branch)
			WriteFile(t, dir, "on-"+o.branch, o.branchLines...)
			Run(t, dir, "add", ".")
			Run(t, dir, "commit", "-m", "branch "+o.branch)
			Run(t, dir, "checkout", "main")
		}
	})
	dir := filepath.Join(t.TempDir(), name)
	if err := copyTree(tmpl, dir); err != nil {
		t.Fatal(err)
	}
	if o.fileURL {
		return "file://" + dir
	}
	return dir
}

// Worktree is a checkout as one of a session's own src/<repo> directories looks:
// on main, with its base commit reachable as origin/main. That ref is what
// repository stats measure a session's work against, so a fixture without it
// reads as unmeasured rather than unchanged.
func Worktree(t *testing.T, path string, opts ...Option) string {
	t.Helper()
	o := options{files: map[string][]string{"README.md": {"base"}}, message: "base"}
	for _, apply := range opts {
		apply(&o)
	}
	tmpl := templateDir(t, "worktree", o, func(dir string) {
		if err := mkdirAll(dir); err != nil {
			t.Fatal(err)
		}
		Run(t, "", "init", "-b", "main", dir)
		for file, lines := range o.files {
			WriteFile(t, dir, file, lines...)
		}
		Run(t, dir, "add", ".")
		Run(t, dir, "commit", "-m", o.message)
		Run(t, dir, "update-ref", "refs/remotes/origin/main", "HEAD")
	})
	if err := mkdirAll(path); err != nil {
		t.Fatal(err)
	}
	if err := copyTree(tmpl, path); err != nil {
		t.Fatal(err)
	}
	return path
}

func Head(t *testing.T, dir string) string {
	t.Helper()
	return output(t, dir, "rev-parse", "HEAD")
}
