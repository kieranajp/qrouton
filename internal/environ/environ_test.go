package environ

import (
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/kieranajp/qrouton/internal/hostos"
)

// Catches a refreshed environment that only some lookups see, so an agent
// starts from the new PATH while its runner is still looked up on the old one.
func TestEveryLookupReadsTheEnvironmentInUse(t *testing.T) {
	t.Cleanup(Reset)
	bin, shadow := t.TempDir(), t.TempDir()
	file := filepath.Join(shadow, "file")
	if err := errors.Join(os.Mkdir(filepath.Join(shadow, "only-here"), 0o755), os.WriteFile(file, nil, 0o644)); err != nil {
		t.Fatal(err)
	}
	tool := filepath.Join(bin, "only-here"+hostos.ExeSuffix)
	if err := os.WriteFile(tool, []byte("#!/bin/sh\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("QR_OWN", "own")
	if Getenv("QR_OWN") != "own" || !slices.Contains(Environ(), "QR_OWN=own") {
		t.Fatal("the process's own environment is not the default")
	}
	next := []string{"PATH=" + strings.Join([]string{"/nowhere", file, shadow, bin}, string(os.PathListSeparator)), "QR_NEW=first", "QR_NEW=last"}
	Use(next)
	next[1] = "QR_NEW=changed"
	if got := Getenv("QR_NEW"); got != "last" {
		t.Fatalf("QR_NEW = %q, want the last entry", got)
	}
	if Getenv("QR_OWN") != "" || slices.Contains(Environ(), "QR_NEW=changed") {
		t.Fatalf("the environment in use is %v", Environ())
	}
	if got, err := LookPath("only-here"); err != nil || got != tool {
		t.Fatalf("LookPath = %q, %v", got, err)
	}
	if cmd := Command(t.Context(), "only-here"); cmd.Path != tool || cmd.Err != nil || !slices.Contains(cmd.Env, "QR_NEW=last") {
		t.Fatalf("Command would run %q, %v with %v", cmd.Path, cmd.Err, cmd.Env)
	}
	if _, err := LookPath("sh"); !errors.Is(err, exec.ErrNotFound) {
		t.Fatalf("LookPath found sh off the PATH in use: %v", err)
	}
}
