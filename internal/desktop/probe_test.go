package desktop

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"
)

// The desktop and the probe share a conversation, but only its driver can change it.
func TestRustProbe(t *testing.T) {
	binary := os.Getenv("QROUTON_TEST_PROBE")
	if binary == "" {
		t.Skip("set QROUTON_TEST_PROBE to the built qrouton-probe")
	}
	dir, err := os.MkdirTemp("/tmp", "qr-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Remove(dir) })
	socket := filepath.Join(dir, "probe.grpc")
	a := newAdapterWorkbench(t, "/bin/sh", "-c", `
        stty -echo
        stty size
        while IFS= read -r line; do printf 'result:%s %s\n' "$line" "$(stty size)"; done
    `)
	if err := wiringOf(a.kernel).host.ServeUnix(socket); err != nil {
		t.Fatal(err)
	}
	sessionDir(t, a.opts.Root, "squid")
	windows := a.pageWindows(t)
	term := &Term{terminals: a.in.terminals}
	id := a.conversation(t)
	if err := term.Start(id, 100, 30); err != nil {
		t.Fatal(err)
	}
	painted(t, a, ptyDataEvent+id, "30 100", false)

	ctx, cancel := context.WithTimeout(t.Context(), time.Minute)
	defer cancel()
	cmd := exec.CommandContext(ctx, binary, socket)
	cmd.Stderr = os.Stderr
	stdin, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	defer func() {
		_ = stdin.Close()
		if err := cmd.Wait(); err != nil {
			t.Error(err)
		}
	}()
	replies := json.NewDecoder(stdout)
	probe := func(command, wantError string) map[string]any {
		t.Helper()
		if _, err := fmt.Fprintln(stdin, command); err != nil {
			t.Fatal(err)
		}
		var got map[string]any
		if err := replies.Decode(&got); err != nil {
			t.Fatal(command, err)
		}
		if code, _ := got["error"].(string); code != wantError {
			t.Fatalf("%s: got %v, want error %q", command, got, wantError)
		}
		return got
	}
	hello := probe("hello", "")
	if got := probe("show squid", ""); got["session"] != "squid" {
		t.Fatal(got)
	}
	a.boot.shell = func(string) []string { return []string{"/bin/sh", "-c", "pwd -P; exec cat"} }
	shell, err := windows.OpenShell()
	if err != nil {
		t.Fatal(err)
	}
	if err := windows.Start(shell, 80, 24); err != nil {
		t.Fatal(err)
	}
	cwd, err := filepath.EvalSymlinks(a.opts.SessionRoot)
	if err != nil {
		t.Fatal(err)
	}
	held(t, a, shell, cwd)
	if got := probe("watch "+a.slug(), ""); got["session"] != a.slug() || got["terminal"] != id {
		t.Fatal(got)
	}
	// The probe offers no window and no chime, so a read that meets one fails.
	remote := wiringOf(a.kernel).remote
	remote.Raise()
	remote.Chime(a.opts.SessionRoot)
	remote.FocusedOn(t.Context(), a.slug(), true)
	waitFor(t, "the desktop to be raised instead", func() bool {
		a.r.mu.Lock()
		defer a.r.mu.Unlock()
		return a.r.focused[mainWindowName] > 0
	})
	if got := probe("attach "+id, ""); got["generation"] != float64(0) {
		t.Fatal(got)
	}
	first := probe("read", "")
	if first["replay"] != true || first["data"] != "30 100\r\n" {
		t.Fatal(first)
	}
	probe("write ignored", "FailedPrecondition")
	probe("resize 40 15", "FailedPrecondition")
	probe("acquire 40 15", "AlreadyExists")
	probe("disconnect", "")

	// Evict the probe's event cursor while its byte offset is still in the ring.
	for range 2048 {
		hubOf(a.kernel).AssemblyRequested("flood", nil)
	}
	if err := term.Write(id, encoded("away\n")); err != nil {
		t.Fatal(err)
	}
	painted(t, a, ptyDataEvent+id, "result:away 30 100", false)
	if got := probe("reconnect", ""); got["client"] != hello["client"] || got["instance"] != hello["instance"] {
		t.Fatal(got, hello)
	}
	replay := probe("read", "")
	if replay["resynced"] != true || replay["replay"] != true || replay["reset"] != false || replay["offset"] != first["next"] || replay["data"] != "result:away 30 100\r\n" {
		t.Fatal(first, replay)
	}

	probe("acquire 41 16 takeover", "")
	probe("resize 45 18", "")
	probe("write probe", "")
	painted(t, a, ptyDataEvent+id, "result:probe 18 45", false)
	if got := probe("read", ""); got["data"] != "result:probe 18 45\r\n" || got["replay"] != false {
		t.Fatal(got)
	}
	if err := term.Reply(id, encoded("stale\n")); err != nil {
		t.Fatal(err)
	}
	drained(t, a.in.terminals, id)
	if err := windows.Write(shell, encoded("still-driving\n")); err != nil {
		t.Fatal(err)
	}
	held(t, a, shell, "still-driving")
	probe("release", "")
	probe("write ignored", "FailedPrecondition")
	probe("detach", "")
}
