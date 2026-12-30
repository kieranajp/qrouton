package main

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/workbench"
)

// recordingWindow stands in for qrouton, which would open a real window. It
// records its arguments, then runs body with the launcher's file as $ready.
func recordingWindow(t *testing.T, body string) (ports workbenchPorts, arguments func() string) {
	t.Helper()
	dir := t.TempDir()
	said, bin := filepath.Join(dir, "arguments"), filepath.Join(dir, "window")
	script := "#!/bin/sh\necho \"$# $*\" >> \"" + said + `"
field() { printf %s "$2" | sed "s/.*\"$1\":\"\([^\"]*\)\".*/\1/"; }
ready="$(dirname "$(field socket "$2")")/$(field ready "$2")"
` + body + "\n"
	if err := os.WriteFile(bin, []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	return workbenchPorts{bin: bin, env: os.Environ()}, func() string {
		body, _ := os.ReadFile(said)
		return strings.TrimSpace(string(body))
	}
}

// Catches a slow sign-in that blocks every launch on this machine, by waiting
// for the launch lock or by holding it.
func TestOpeningAnotherMachineTakesNoLaunchLock(t *testing.T) {
	ports, arguments := recordingWindow(t, `printf ready > "$ready"; exec sleep 1`)
	err := workbench.WithLaunchLock(func() error {
		ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
		defer cancel()
		return ports.Open(ctx, farHost, "")
	})
	if err != nil || !strings.Contains(arguments(), `"host":"forge"`) {
		t.Fatalf("opening a host's window under the lock = %v, after %q", err, arguments())
	}
}

// Catches a host that cannot be reached falling back on this machine's daemon.
func TestOpeningAnotherMachineThatFailsTouchesNoLocalDaemon(t *testing.T) {
	ports, _ := recordingWindow(t, `printf 'failed: no such host' > "$ready"; exit 1`)
	received := eavesdrop(t)
	if err := ports.Open(t.Context(), farHost, ""); err == nil || err.Error() != "no such host" {
		t.Fatalf("a host that failed = %v", err)
	}
	sentNothing(t, received)
}

// Catches a way back to this machine that skips the ordinary launch, opens the other
// desktop, or hides why it failed.
func TestOpeningAnotherMachineGoesBackByAnOrdinaryLaunch(t *testing.T) {
	ports, arguments := recordingWindow(t, "exit 0")
	if err := ports.Open(t.Context(), "", ""); err != nil || arguments() != "2 --desktop wails" {
		t.Fatalf("a launch here = %v, with arguments %q", err, arguments())
	}
	ports, _ = recordingWindow(t, "echo 'qrouton: no display' >&2; exit 1")
	if err := ports.Open(t.Context(), "", ""); err == nil || err.Error() != "qrouton: no display" {
		t.Fatalf("a launch here that failed = %v", err)
	}
	ports, _ = recordingWindow(t, "exec sleep 30")
	ctx, cancel := context.WithTimeout(t.Context(), 200*time.Millisecond)
	defer cancel()
	if err := ports.Open(ctx, "", ""); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("a launch here that was cancelled = %v", err)
	}
}
