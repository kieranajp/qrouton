//go:build !windows

package agentevent

import (
	"path/filepath"
	"syscall"
	"testing"
)

func TestCodexIdentityRejectsUnavailableAndSpecialFiles(t *testing.T) {
	dir := t.TempDir()
	fifo := filepath.Join(dir, "pipe")
	if err := syscall.Mkfifo(fifo, 0600); err != nil {
		t.Fatal(err)
	}
	for _, path := range []string{"", "relative.jsonl", filepath.Join(dir, "missing"), dir, fifo, "/dev/null"} {
		if got := codexTaskName(path, "child"); got != "" {
			t.Fatalf("%s name = %q", path, got)
		}
	}
	if got := codexTaskName(identityFile(t, identityRecord("", "/root/review")), ""); got != "" {
		t.Fatalf("empty UUID name = %q", got)
	}
}
