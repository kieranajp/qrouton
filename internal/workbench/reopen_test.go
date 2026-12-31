package workbench

import (
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"
)

// Catches sessions reopened from a list of long ago, or one that cannot be read
// and stays to trouble every later daemon.
func TestOnlyARecentReopenListIsUsed(t *testing.T) {
	want := ReopenList{Socket: "/old.sock", Written: time.Now(), Sessions: []string{"octopus"}}
	if err := SaveReopen(want); err != nil {
		t.Fatal(err)
	}
	dir, err := SocketDirectory()
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(dir, reopenName)
	if info, err := os.Stat(path); err != nil || info.Mode().Perm() != 0o600 {
		t.Fatalf("the list is %v, %v", info, err)
	}
	if got, err := ReadReopen(); err != nil || got.Socket != want.Socket || !slices.Equal(got.Sessions, want.Sessions) {
		t.Fatalf("read %+v, %v", got, err)
	}

	want.Written = time.Now().Add(-2 * reopenLimit)
	if err := SaveReopen(want); err != nil {
		t.Fatal(err)
	}
	if got, err := ReadReopen(); err != nil || got.Socket != "" || got.Sessions != nil {
		t.Fatalf("an old list = %+v, %v", got, err)
	}
	if err := os.WriteFile(path, []byte("{"), 0o600); err != nil {
		t.Fatal(err)
	}
	if got, err := ReadReopen(); err == nil || got.Sessions != nil {
		t.Fatalf("a broken list = %+v, %v", got, err)
	}
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("the broken list is still there: %v", err)
	}
}
