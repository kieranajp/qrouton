package build_test

import (
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"testing"
)

// Catches an install that leaves the old command on PATH beside the new one, puts
// the window where qrouton will not look, or leaves something behind when removed.
func TestInstallReplacesTheOldCommandAndUninstallLeavesNothing(t *testing.T) {
	checkout, prefix := t.TempDir(), t.TempDir()
	makefile, err := os.ReadFile("../Makefile")
	if err != nil {
		t.Fatal(err)
	}
	for path, body := range map[string][]byte{
		filepath.Join(checkout, "Makefile"):          makefile,
		filepath.Join(checkout, "qrouton"):           []byte("launcher"),
		filepath.Join(checkout, "qrouton-window"):    []byte("window"),
		filepath.Join(prefix, "bin", "qrouton-gpui"): []byte("old window"),
	} {
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, body, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	run := func(target string, want ...string) {
		t.Helper()
		// -o leaves the two programs as they are, so nothing is compiled.
		cmd := exec.CommandContext(t.Context(), "make", "-C", checkout, "-o", "build", "-o", "window-build", target, "BINDIR="+filepath.Join(prefix, "bin"))
		cmd.Env = append(os.Environ(), "HOME="+t.TempDir(), "MAKEFLAGS=")
		if out, err := cmd.CombinedOutput(); err != nil {
			t.Fatalf("make %s: %v\n%s", target, err, out)
		}
		var found []string
		for _, pattern := range []string{"bin/*", "lib/*", "lib/*/*"} {
			matches, _ := filepath.Glob(filepath.Join(prefix, pattern))
			for _, match := range matches {
				name, _ := filepath.Rel(prefix, match)
				found = append(found, name)
			}
		}
		if !slices.Equal(found, want) {
			t.Fatalf("make %s left %q, want %q", target, found, want)
		}
	}
	run("install", "bin/qrouton", "lib/qrouton", "lib/qrouton/qrouton-window")
	run("uninstall")
}

// Catches a window built under another label than the launcher's, which refuses to switch to guided.
func TestTheWindowTakesTheLaunchersLabel(t *testing.T) {
	checkout, tools := t.TempDir(), t.TempDir()
	makefile, err := os.ReadFile("../Makefile")
	if err != nil {
		t.Fatal(err)
	}
	for path, body := range map[string]string{
		filepath.Join(checkout, "Makefile"):      string(makefile),
		filepath.Join(checkout, "qrouton"):       "#!/bin/sh\n[ \"$*\" = 'internal build' ] && echo abc-123\n",
		filepath.Join(checkout, "desktop", "ok"): "",
		filepath.Join(tools, "cargo"):            "#!/bin/sh\nmkdir -p target/release && printf %s \"$QROUTON_BUILD\" > target/release/qrouton-window\n",
	} {
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(body), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	cmd := exec.CommandContext(t.Context(), "make", "-C", checkout, "-o", "build", "window-build")
	cmd.Env = append(os.Environ(), "PATH="+tools+string(os.PathListSeparator)+os.Getenv("PATH"), "MAKEFLAGS=", "QROUTON_BUILD=")
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("make window-build: %v\n%s", err, out)
	}
	if label, err := os.ReadFile(filepath.Join(checkout, "qrouton-window")); err != nil || string(label) != "abc-123" {
		t.Fatalf("the window is labelled %q, %v", label, err)
	}
}
