package status

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/kieranajp/qrouton/internal/kinds"
	"github.com/kieranajp/qrouton/internal/session"
)

// Catches a path built for Windows and walked through io/fs, which takes only
// forward slashes and finds nothing under any other.
func TestOnWindowsBothKindsOfDocumentAreListed(t *testing.T) {
	root := t.TempDir()
	worktree := filepath.Join(root, "src", "api")
	for _, dir := range []string{filepath.Join(root, "thoughts", "shared"), filepath.Join(worktree, "thoughts")} {
		plans := filepath.Join(dir, "plans")
		if err := os.MkdirAll(plans, 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(plans, "P1-refunds.md"), []byte("# Refunds\n"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	scan := &titleScan{next: map[string]cachedTitle{}}
	shared := documents(root, scan)
	if len(shared) != 1 || shared[0].Name != "P1-refunds.md" || shared[0].Title != "Refunds" || shared[0].Kind != kinds.Plan.Label() || shared[0].ID != "P1" {
		t.Errorf("shared documents = %+v", shared)
	}
	repos := repositoryDocuments(root, []session.ManifestRepo{{Name: "api", WorktreePath: "src/api"}}, scan)
	if len(repos) != 1 || len(repos[0].Documents) != 1 || repos[0].Documents[0].Name != "plans/P1-refunds.md" || repos[0].Documents[0].Title != "Refunds" {
		t.Errorf("repository documents = %+v", repos)
	}
}
