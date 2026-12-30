//go:build !headless

package main

import (
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"

	v1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// Catches a host's window that could open one of the host's paths on this
// machine, or restart or revive the daemon here.
func TestARemoteWindowRunsNothingHere(t *testing.T) {
	for _, host := range []string{"", farHost} {
		opts := testPorts(&config.Config{}, "", launch.EditorCommand{}).withHost(host).windowOptions()
		here := host == ""
		if (opts.Relauncher != nil) != here || (opts.Reviver != nil) != here || opts.Opener == nil || opts.Host != host {
			t.Errorf("host %q: relauncher %v, reviver %v, opener %v", host, opts.Relauncher != nil, opts.Reviver != nil, opts.Opener != nil)
		}
		if opened := len(opts.Launcher.Reveal("/p")) + len(opts.Launcher.OpenText("/p")); (opened > 0) != here {
			t.Errorf("host %q: a window's opening commands hold %d words", host, opened)
		}
		if copied := len(opts.Launcher.CopyImage("/p.png")) + len(opts.Launcher.CopyFile("/p.mp4")); !here && copied > 0 {
			t.Errorf("host %q: a window's copying commands hold %d words", host, copied)
		}
	}
}

func (p workbenchPorts) withHost(host string) workbenchPorts {
	p.spec.Host = host
	return p
}

// Catches a launch from ssh or a console that leaves a daemon behind for a window
// that cannot open, and one that loses its ticket or stops possess.
func TestNoDisplayStartsNothingButStillDeliversATicket(t *testing.T) {
	if runtime.GOOS != "linux" {
		t.Skip("only Linux names its display in the environment")
	}
	h := newHost(t)
	bin := h.gpuiLauncher(t)
	h.companion(t, "exit 1")
	t.Setenv("WAYLAND_DISPLAY", "")
	t.Setenv("XDG_RUNTIME_DIR", t.TempDir())
	refused := func(args ...string) {
		t.Helper()
		out, err := exec.CommandContext(t.Context(), bin, args...).CombinedOutput()
		if err == nil || !strings.Contains(string(out), errNoDisplay.Error()) {
			t.Fatalf("%q = %q, %v", args, out, err)
		}
	}
	refused()
	refused("--desktop", "gpui")
	if err := os.Unsetenv("WAYLAND_DISPLAY"); err != nil {
		t.Fatal(err)
	}
	refused("--ticket=https://linear.app/acme/issue/T-1")
	if d := workbench.Discover(); d.Socket != "" {
		t.Fatalf("a daemon started: %+v", d)
	}
	if out, err := h.run(); err != nil {
		t.Fatalf("possess = %q, %v", out, err)
	}
	conn := h.window(t, workbench.Discover().Socket)
	if out, err := exec.CommandContext(t.Context(), bin, "--ticket=https://linear.app/acme/issue/T-2").CombinedOutput(); err != nil {
		t.Fatalf("a ticket for an open window = %q, %v", out, err)
	}
	offer, err := v1.NewAssemblyServiceClient(conn).Pending(t.Context(), &v1.AssemblyServicePendingRequest{})
	if err != nil || !strings.HasSuffix(offer.GetTicket(), "/T-2") {
		t.Fatalf("offered %v, %v", offer, err)
	}
	if opened := windowsLogged(t, h); len(opened) != 0 {
		t.Fatalf("windows were tried: %q", opened)
	}
}

// Catches refusing a launch from ssh or an old terminal where a desktop still
// answers, sending a window there without its address, and trusting a socket that a
// dead desktop left behind.
func TestNoDisplayStillFindsADesktopOnTheDefaultSocket(t *testing.T) {
	if runtime.GOOS != "linux" {
		t.Skip("only Linux names its display in the environment")
	}
	in := newInstall(t)
	bin := in.gpuiLauncher(t)
	stub := in.companion(t, `printf %s "$WAYLAND_DISPLAY" > "$0.display"; printf 1 > "$ready"`)
	dir, err := os.MkdirTemp("", "display")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	t.Setenv("WAYLAND_DISPLAY", "")
	launch := func() (string, error) {
		out, err := exec.CommandContext(t.Context(), bin, "--desktop", "gpui").CombinedOutput()
		return string(out), err
	}
	refused := func(where, runtimeDir string) {
		t.Helper()
		t.Setenv("XDG_RUNTIME_DIR", runtimeDir)
		if out, err := launch(); err == nil || !strings.Contains(out, errNoDisplay.Error()) {
			t.Fatalf("with %s = %q, %v", where, out, err)
		}
	}
	refused("nowhere to look", "")
	refused("no socket", dir)
	desktop, err := net.ListenUnix("unix", &net.UnixAddr{Name: filepath.Join(dir, "wayland-0"), Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	if out, err := launch(); err != nil {
		t.Fatalf("with a desktop listening = %q, %v", out, err)
	}
	if display, err := os.ReadFile(stub + ".display"); err != nil || string(display) != "wayland-0" {
		t.Fatalf("the window was sent to %q, %v", display, err)
	}
	desktop.SetUnlinkOnClose(false)
	if err := desktop.Close(); err != nil {
		t.Fatal(err)
	}
	refused("a socket nobody answers", dir)
}
