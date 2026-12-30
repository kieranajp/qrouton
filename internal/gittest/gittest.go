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
	"strings"
	"sync"
	"testing"
)

// identity is the committer every test repository commits as. Passed per
// invocation rather than written into a config, so a repository built here
// commits the same way whatever the machine's global git config says — and
// gpgsign off, or a developer with a signing key cannot run the suite. Maintenance
// is off too, since git leaves it running, and its lock vanishes during a copy.
var identity = []string{
	"-c", "user.name=qrouton test",
	"-c", "user.email=test@qrouton.invalid",
	"-c", "commit.gpgsign=false",
	"-c", "maintenance.auto=false",
}

type templateEntry struct {
	rel    string
	isDir  bool
	isLink bool
	link   string
	mode   fs.FileMode
	data   []byte
}

var (
	templateMu sync.Mutex
	templates  = map[string][]templateEntry{}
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

func templateEntries(t *testing.T, kind string, o options, build func(dir string)) []templateEntry {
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
	if entries, ok := templates[key]; ok {
		return entries
	}
	root, err := os.MkdirTemp("", "qrouton-gittest-*")
	if err != nil {
		t.Fatal(err)
	}
	defer os.RemoveAll(root)
	dir := filepath.Join(root, "repo")
	build(dir)
	entries, err := snapshotTree(dir)
	if err != nil {
		t.Fatal(err)
	}
	templates[key] = entries
	return entries
}

func snapshotTree(src string) ([]templateEntry, error) {
	var entries []templateEntry
	err := filepath.WalkDir(src, func(path string, d fs.DirEntry, err error) error {
		if err != nil {
			return err
		}
		rel, err := filepath.Rel(src, path)
		if err != nil {
			return err
		}
		if d.IsDir() {
			entries = append(entries, templateEntry{rel: rel, isDir: true})
			return nil
		}
		if d.Type()&os.ModeSymlink != 0 {
			link, err := os.Readlink(path)
			if err != nil {
				return err
			}
			entries = append(entries, templateEntry{rel: rel, isLink: true, link: link})
			return nil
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
		entries = append(entries, templateEntry{rel: rel, mode: mode, data: data})
		return nil
	})
	return entries, err
}

func writeTemplate(entries []templateEntry, dst string) error {
	for _, e := range entries {
		target := filepath.Join(dst, e.rel)
		switch {
		case e.isDir:
			if err := os.MkdirAll(target, 0o755); err != nil {
				return err
			}
		case e.isLink:
			if err := os.Symlink(e.link, target); err != nil {
				return err
			}
		default:
			if err := os.WriteFile(target, e.data, e.mode); err != nil {
				return err
			}
		}
	}
	return nil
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
	entries := templateEntries(t, "origin", o, func(dir string) {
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
	if err := writeTemplate(entries, dir); err != nil {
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
	entries := templateEntries(t, "worktree", o, func(dir string) {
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
	if err := writeTemplate(entries, path); err != nil {
		t.Fatal(err)
	}
	return path
}

func Head(t *testing.T, dir string) string {
	t.Helper()
	return output(t, dir, "rev-parse", "HEAD")
}
