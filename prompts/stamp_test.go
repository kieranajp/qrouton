package prompts

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"testing/fstest"

	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

func agentLoader(body string) PromptLoader {
	return NewFSLoader(fstest.MapFS{
		"agents/code-reviewer.md": {Data: []byte("---\nname: code-reviewer\ndescription: Reviews changes.\ntools: Read, Grep\n---\n\n" + body + "\n")},
	})
}

// Every launch re-stamps, so an agent file the user authored under a name
// qrouton also ships would otherwise be destroyed on every launch.
func TestStampRefusesToReplaceAUserOwnedAgentFile(t *testing.T) {
	dir := t.TempDir()
	agent := filepath.Join(dir, claudeAgentsDir, "code-reviewer.md")
	if err := os.MkdirAll(filepath.Dir(agent), dirMode); err != nil {
		t.Fatal(err)
	}
	mine := "---\nname: code-reviewer\n---\n\nMy own reviewer.\n"
	if err := os.WriteFile(agent, []byte(mine), fileMode); err != nil {
		t.Fatal(err)
	}

	err := Stamp(context.Background(), dir, agentLoader("Ours."), OrchestratorAsset)
	if !errors.Is(err, ErrUserOwnedAsset) {
		t.Fatalf("stamping over a user's agent file returned %v", err)
	}
	content, err := os.ReadFile(agent)
	if err != nil {
		t.Fatal(err)
	}
	if string(content) != mine {
		t.Fatalf("the user's agent file was rewritten:\n%s", content)
	}
}

func TestStampReplacesItsOwnAgentFiles(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	if err := Stamp(ctx, dir, agentLoader("First."), OrchestratorAsset); err != nil {
		t.Fatal(err)
	}
	if err := Stamp(ctx, dir, agentLoader("Second."), OrchestratorAsset); err != nil {
		t.Fatalf("re-stamping our own agent file: %v", err)
	}
	for _, agent := range []string{
		filepath.Join(dir, claudeAgentsDir, "code-reviewer.md"),
		filepath.Join(dir, codexAgentsDir, "code-reviewer.toml"),
		filepath.Join(dir, agyAgentsDir, "code-reviewer", agyAgentFileName),
	} {
		content, err := os.ReadFile(agent)
		if err != nil {
			t.Fatal(err)
		}
		if !strings.Contains(string(content), "Second.") || strings.Contains(string(content), "First.") {
			t.Fatalf("%s was not replaced:\n%s", agent, content)
		}
	}
}

// Catches a launch that leaves the folder the prompts name missing, or a relaunch
// that deletes work in progress.
func TestStampCreatesTheScratchFolder(t *testing.T) {
	dir := t.TempDir()
	stamp := func() {
		t.Helper()
		if err := Stamp(context.Background(), dir, agentLoader("Ours."), OrchestratorAsset); err != nil {
			t.Fatal(err)
		}
	}
	stamp()
	work := filepath.Join(dir, ".qrouton", "scratch", "in-progress.txt")
	if err := os.WriteFile(work, []byte("half done"), fileMode); err != nil {
		t.Fatal(err)
	}
	stamp()
	if content, err := os.ReadFile(work); err != nil || string(content) != "half done" {
		t.Fatalf("scratch work after a second stamp = %q, %v", content, err)
	}
}

// Catches a launch that writes prompts or scratch work through a link out of the
// session, or that clears whatever is in the way.
func TestStampRefusesASessionDirectoryThatIsNotReal(t *testing.T) {
	link := func(target string) func(*testing.T, string) {
		return func(t *testing.T, path string) {
			t.Helper()
			if err := os.Symlink(target, path); err != nil {
				t.Fatal(err)
			}
		}
	}
	file := func(t *testing.T, path string) {
		t.Helper()
		if err := os.WriteFile(path, []byte("mine"), fileMode); err != nil {
			t.Fatal(err)
		}
	}
	outside := t.TempDir()
	kept := filepath.Join(outside, "kept.txt")
	file(t, kept)
	missing := filepath.Join(t.TempDir(), "missing")

	private := ".qrouton"
	scratch := filepath.Join(private, "scratch")
	stamped := filepath.Join(private, "prompts")
	skill := filepath.Join(stamped, skillsDirName, "qrouton-plan")
	for name, tc := range map[string]struct {
		path  string
		place func(*testing.T, string)
	}{
		"linked scratch":           {scratch, link(outside)},
		"dangling scratch":         {scratch, link(missing)},
		"file as scratch":          {scratch, file},
		"linked private folder":    {private, link(outside)},
		"dangling private folder":  {private, link(missing)},
		"file as a private folder": {private, file},
		"linked prompts":           {stamped, link(outside)},
		"dangling prompts":         {stamped, link(missing)},
		"file as prompts":          {stamped, file},
		"linked skill":             {skill, link(outside)},
		"dangling skill":           {skill, link(missing)},
		"linked skill references":  {filepath.Join(skill, "references"), link(outside)},
	} {
		t.Run(name, func(t *testing.T) {
			dir := t.TempDir()
			path := filepath.Join(dir, tc.path)
			if err := os.MkdirAll(filepath.Dir(path), dirMode); err != nil {
				t.Fatal(err)
			}
			tc.place(t, path)
			before, err := os.Lstat(path)
			if err != nil {
				t.Fatal(err)
			}
			target, _ := os.Readlink(path)

			err = Stamp(context.Background(), dir, NewEmbeddedLoader(), OrchestratorAsset)
			if !errors.Is(err, sessionpaths.ErrNotRealDirectory) || !strings.Contains(err.Error(), "remove "+path+",") {
				t.Errorf("Stamp = %v, want ErrNotRealDirectory naming %s", err, path)
			}
			after, err := os.Lstat(path)
			if err != nil {
				t.Fatal(err)
			}
			if !os.SameFile(before, after) {
				t.Error("the path in the way was replaced")
			}
			if now, _ := os.Readlink(path); now != target {
				t.Errorf("the link now points at %q, want %q", now, target)
			}
			if after.Mode().IsRegular() {
				if content, err := os.ReadFile(path); err != nil || string(content) != "mine" {
					t.Errorf("the file in the way = %q, %v", content, err)
				}
			}
			entries, err := os.ReadDir(outside)
			if err != nil || len(entries) != 1 {
				t.Errorf("the link's target holds %v, %v; want only its own file", entries, err)
			}
			if content, err := os.ReadFile(kept); err != nil || string(content) != "mine" {
				t.Errorf("the target's file = %q, %v", content, err)
			}
			if _, err := os.Lstat(missing); !os.IsNotExist(err) {
				t.Errorf("a dangling link's target was created: %v", err)
			}
			for _, written := range []string{claudeAgentsDir, filepath.Join(stamped, OrchestratorAsset), filepath.Join(stamped, AssistantAsset)} {
				if _, err := os.Stat(filepath.Join(dir, written)); err == nil {
					t.Errorf("%s was written before the refusal", written)
				}
			}
		})
	}
}

// Catches a check that refuses a session because a folder above it is a link, as
// the system temporary folder is on macOS.
func TestStampAcceptsARootReachedThroughALink(t *testing.T) {
	real := t.TempDir()
	dir := filepath.Join(t.TempDir(), "linked")
	if err := os.Symlink(real, dir); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if err := Stamp(context.Background(), dir, agentLoader("Ours."), OrchestratorAsset); err != nil {
			t.Fatal(err)
		}
	}
	if info, err := os.Lstat(filepath.Join(real, ".qrouton", "scratch")); err != nil || !info.IsDir() {
		t.Fatalf("the scratch folder behind the link = %v, %v", info, err)
	}
}
