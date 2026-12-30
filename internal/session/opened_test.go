package session

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

func TestMarkOpenedRoundTripsThroughLastOpened(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	at := time.Now().UTC()
	if err := MarkOpened(root, at); err != nil {
		t.Fatal(err)
	}
	got, ok := LastOpened(root)
	if !ok {
		t.Fatal("a session just stamped reads as one this workbench never showed")
	}
	if !got.Equal(at) {
		t.Fatalf("stamp read back as %v, want %v", got, at)
	}
}

func TestLastOpenedReadsAnUnusableStampAsNeverShown(t *testing.T) {
	t.Parallel()
	if at, ok := LastOpened(t.TempDir()); ok || !at.IsZero() {
		t.Fatalf("LastOpened with no stamp = %v, %v; want the zero time and false", at, ok)
	}
	root := t.TempDir()
	if err := os.MkdirAll(sessionpaths.Dir(root), dirMode); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(sessionpaths.Opened(root), []byte("last tuesday"), fileMode); err != nil {
		t.Fatal(err)
	}
	if at, ok := LastOpened(root); ok || !at.IsZero() {
		t.Fatalf("LastOpened on an unparseable stamp = %v, %v; want the zero time and false", at, ok)
	}
}

func TestMarkOpenedLeavesTheManifestByteForByte(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	if err := WriteManifest(root, Manifest{Slug: "webhook", Name: "webhook retry", Mode: ModeRPI}); err != nil {
		t.Fatal(err)
	}
	before, err := os.ReadFile(sessionpaths.Manifest(root))
	if err != nil {
		t.Fatal(err)
	}
	if err := MarkOpened(root, time.Now()); err != nil {
		t.Fatal(err)
	}
	after, err := os.ReadFile(sessionpaths.Manifest(root))
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(before, after) {
		t.Fatalf("stamping rewrote the manifest, so a stamp holding a stale copy can revert an escalation\nbefore: %s\nafter:  %s", before, after)
	}
}

func TestPreferredUsesTheLatestStampAndFallsBackToCreationTime(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	sessions := []Manifest{
		{Slug: "octopus", CreatedAt: time.Now().Add(-48 * time.Hour)},
		{Slug: "kraken", CreatedAt: time.Now()},
	}
	if got, ok := Preferred(root, sessions); !ok || got.Slug != "kraken" {
		t.Fatalf("Preferred without stamps = %q, %v; want kraken", got.Slug, ok)
	}
	if err := MarkOpened(filepath.Join(root, "octopus"), time.Now()); err != nil {
		t.Fatal(err)
	}
	if got, ok := Preferred(root, sessions); !ok || got.Slug != "octopus" {
		t.Fatalf("Preferred with a stamp = %q, %v; want octopus", got.Slug, ok)
	}
	if got, ok := Preferred(root, nil); ok || got.Slug != "" {
		t.Fatalf("Preferred without sessions = %q, %v", got.Slug, ok)
	}
}

// Catches a writer that runs outside a launch and follows a linked private
// folder. The session must still load, so the user can see it and its error.
func TestNothingIsWrittenThroughALinkedPrivateFolder(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	dir, outside := filepath.Join(root, "octopus"), t.TempDir()
	if err := os.Mkdir(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := WriteManifest(dir, Manifest{Slug: "octopus", Mode: ModeAssistant}); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, sessionpaths.Dir(dir)); err != nil {
		t.Fatal(err)
	}
	for name, write := range map[string]func() error{
		"opened":       func() error { return MarkOpened(dir, time.Now()) },
		"conversation": func() error { return RecordConversation(dir, testConversation()) },
		"notice":       func() error { return QueueAgentNotice(dir, "hello") },
		"manifest":     func() error { return SetMode(dir, ModeRPI) },
	} {
		if err := write(); !errors.Is(err, sessionpaths.ErrNotRealDirectory) {
			t.Errorf("%s = %v, want ErrNotRealDirectory", name, err)
		}
	}
	if err := WriteManifest(dir, Manifest{Slug: "octopus", Mode: ModeRPI}); err != nil {
		t.Errorf("a manifest outside the private folder was refused: %v", err)
	}
	if entries, err := os.ReadDir(outside); err != nil || len(entries) != 0 {
		t.Errorf("the link's target holds %v, %v", entries, err)
	}
	if listed, err := Scan(root); err != nil || len(listed) != 1 {
		t.Errorf("listed sessions = %v, %v", listed, err)
	}
}
