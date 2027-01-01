package status

import (
	"errors"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

// Catches a folder's name or a file's prefix passing an asset's notes off as a plan or an audit.
func TestMarkdownAmongTheAssetsIsANoteOrSlides(t *testing.T) {
	dir := sessionDir(t, t.TempDir(), session.Manifest{Slug: "assets"})
	for name, text := range map[string]string{
		"plans/x.md":    "# Plan\n",
		"A1-x.md":       "# Audit\n",
		"talk/P2-x.md":  "---\nmarp: true\n---\n# Talk\n",
		"talk/notes.md": "# Notes\n",
	} {
		sessionDoc(t, dir, "../assets/"+name, time.Now())
		if err := os.WriteFile(filepath.Join(dir, sessionpaths.AssetsFolder, name), []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	docs := Read(dir).Documents
	if len(docs) != 4 {
		t.Fatalf("listed %+v, want 4 documents", docs)
	}
	for _, doc := range docs {
		want := KindNote
		if doc.Title == "Talk" {
			want = KindSlides
		}
		if doc.Kind != want || doc.ID != "" {
			t.Errorf("%s is a %s with the ID %q, want a %s with none", doc.Path, doc.Kind, doc.ID, want)
		}
	}
}

// Catches a menu full of rows called Untitled, which nobody can tell apart.
func TestAnUntitledDocumentWithNoNumberShowsItsFilename(t *testing.T) {
	dir := sessionDir(t, t.TempDir(), session.Manifest{Slug: "untitled"})
	sessionDoc(t, dir, "../release-notes-1.0.0.md", time.Now())
	sessionDoc(t, dir, "plans/P1-rollout.md", time.Now().Add(-time.Minute))
	var reader Reader
	for range 2 {
		docs := reader.Read(dir).Documents
		if len(docs) != 2 || docs[0].Title != "release-notes-1.0.0" || docs[1].Title != untitled {
			t.Fatalf("documents = %+v", docs)
		}
	}
}

// Catches a document that calls itself Untitled losing that title to its filename.
func TestADocumentTitledUntitledKeepsItsTitle(t *testing.T) {
	dir := sessionDir(t, t.TempDir(), session.Manifest{Slug: "named"})
	for name, text := range map[string]string{
		"heading.md": "# Untitled\n",
		"front.md":   "---\ntitle: Untitled\n---\nBody\n",
	} {
		sessionDoc(t, dir, name, time.Now())
		if err := os.WriteFile(filepath.Join(sessionpaths.Thoughts(dir), name), []byte(text), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	var reader Reader
	for range 2 {
		docs := reader.Read(dir).Documents
		if len(docs) != 2 || docs[0].Title != "Untitled" || docs[1].Title != "Untitled" {
			t.Fatalf("documents = %+v", docs)
		}
	}
}

// Catches nested media dropped, a folder without media listed, or the loose
// files merged with a real folder called Unsorted.
func TestGalleriesAreTheAssetFoldersThenTheLooseMedia(t *testing.T) {
	dir := sessionDir(t, t.TempDir(), session.Manifest{Slug: "galleries"})
	outside := t.TempDir()
	for _, name := range []string{
		"Unsorted/one.png",
		"platform/mac/02.PNG", "platform/mac/01.png", "platform/linux/a.mp4", "platform/readme.md",
		"scripts/run.sh",
		".cache/thumb.png",
		"loose.png", "another.webp", "loose.sync-conflict-20261012-120000-ABCDEFG.png", "patch.diff",
	} {
		sessionDoc(t, dir, "../assets/"+name, time.Now())
	}
	if err := os.WriteFile(filepath.Join(outside, "private.png"), []byte("x"), 0o644); err != nil {
		t.Fatal(err)
	}
	for _, link := range []string{"linked", "platform/linked.png"} {
		target := outside
		if filepath.Ext(link) != "" {
			target = filepath.Join(outside, "private.png")
		}
		if err := os.Symlink(target, filepath.Join(dir, sessionpaths.AssetsFolder, link)); err != nil {
			t.Fatal(err)
		}
	}
	want := []Gallery{
		{Name: "Unsorted", Folder: "thoughts/assets/Unsorted", Count: 1},
		{Name: "platform", Folder: "thoughts/assets/platform", Count: 3},
		{Name: "Unsorted", Folder: "thoughts/assets", Count: 2},
	}
	if got := Read(dir).Galleries; !reflect.DeepEqual(got, want) {
		t.Fatalf("galleries = %+v, want %+v", got, want)
	}
	for folder, want := range map[string][]string{
		"thoughts/assets":          {"thoughts/assets/another.webp", "thoughts/assets/loose.png"},
		"thoughts/assets/Unsorted": {"thoughts/assets/Unsorted/one.png"},
		"thoughts/assets/platform": {
			"thoughts/assets/platform/linux/a.mp4", "thoughts/assets/platform/mac/01.png", "thoughts/assets/platform/mac/02.PNG",
		},
	} {
		if got, err := GalleryFiles(dir, folder); err != nil || !slices.Equal(got, want) {
			t.Errorf("%s holds %v, %v; want %v", folder, got, err, want)
		}
	}
	for _, folder := range []string{
		"", "thoughts", "thoughts/shared", "thoughts/assets/", "thoughts/assets/..", "thoughts/assets/../assets/platform",
		"thoughts/assets/platform/mac", "thoughts/assets/scripts", "thoughts/assets/.cache", "thoughts/assets/linked",
		"thoughts/assets/missing", filepath.Join(dir, "thoughts/assets/platform"),
	} {
		if files, err := GalleryFiles(dir, folder); !errors.Is(err, ErrNoSuchGallery) {
			t.Errorf("%q gave %v, %v; want ErrNoSuchGallery", folder, files, err)
		}
	}
}
