package diagram

import (
	"bytes"
	"io/fs"
	"os"
	"path/filepath"
	"testing"
)

// The daemon builds without desktop/, so it cannot embed that copy. A change to
// one alone would measure labels in letters the client does not draw.
func TestFontsMatchTheDesktops(t *testing.T) {
	t.Parallel()
	files, err := fs.ReadDir(fontFiles, "fonts")
	if err != nil {
		t.Fatal(err)
	}
	if len(files) != 7 {
		t.Errorf("%d files are embedded, want five faces and two licences", len(files))
	}
	for _, file := range files {
		ours, err := fontFiles.ReadFile(fontDirectory + file.Name())
		if err != nil {
			t.Fatal(err)
		}
		theirs, err := os.ReadFile(filepath.Join("..", "..", "desktop", "assets", "fonts", file.Name()))
		if err != nil {
			t.Fatal(err)
		}
		if !bytes.Equal(ours, theirs) {
			t.Errorf("%s differs from the desktop's", file.Name())
		}
	}
}
