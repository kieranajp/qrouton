//go:build !headless

package main

import (
	"bufio"
	"context"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// Catches a window left dead after a crash, typing repeated into the resumed session,
// a failure that hides its reason or that Retry cannot mend, and a daemon that comes back after the user stopped it.
func TestGPUICrash(t *testing.T) {
	if os.Getenv("QROUTON_TEST_GPUI") != "crash" {
		t.Skip("use make gpui-crash-check")
	}
	binary := gpuiTestBinary(t, "crash")
	in := newInstall(t)
	heard := filepath.Join(in.records, "heard")
	agent := filepath.Join(in.records, "agent")
	script := "#!/bin/sh\necho \"started $$\"\nwhile read -r line; do echo \"$line\" >> '" + heard + "'; echo \"received $line\"; done\n"
	if err := os.WriteFile(agent, []byte(script), 0o700); err != nil {
		t.Fatal(err)
	}
	in.save(t, &config.Config{Root: in.root, Welcomed: true, ThoughtsPlacementChecked: true, Launch: map[string][]string{"codex": {agent}}})

	dir, err := os.MkdirTemp(filepath.Dir(binary), "crash-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	client, launcher := filepath.Join(dir, gpuiName), in.launcherIn(t, dir)
	if err := os.Link(binary, client); err != nil {
		t.Fatal(err)
	}
	endpoint := workbench.GRPCPath(in.start(t))
	ctx, cancel := context.WithTimeout(t.Context(), 90*time.Second)
	defer cancel()
	window := exec.CommandContext(ctx, client, "--exact", "--nocapture", "a_window_outlives_a_crash_and_respects_a_stop")
	window.Env = append(os.Environ(), "QROUTON_CRASH_ENDPOINT="+endpoint)
	window.Stderr = os.Stderr
	output, err := window.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := window.Start(); err != nil {
		t.Fatal(err)
	}
	var steps []string
	passed := false
	lines := bufio.NewScanner(io.TeeReader(output, os.Stdout))
	settings, err := os.ReadFile(config.Path())
	if err != nil {
		t.Fatal(err)
	}
	configure := func(body []byte) {
		if err := os.WriteFile(config.Path(), body, 0o600); err != nil {
			t.Fatal(err)
		}
	}
	for lines.Scan() {
		switch line := lines.Text(); {
		case line == "crash":
			in.crash(t)
			steps = append(steps, line)
		case line == "break":
			configure([]byte("{"))
			in.crash(t)
			steps = append(steps, line)
		case line == "mend":
			configure(settings)
			steps = append(steps, line)
		case line == "stop":
			if out, err := exec.CommandContext(ctx, launcher, "possess", "stop", "--force").CombinedOutput(); err != nil {
				t.Fatalf("possess stop = %q, %v", out, err)
			}
			steps = append(steps, line)
		case strings.HasPrefix(line, "test result: ok. 1 passed"):
			passed = true
		}
	}
	if err := window.Wait(); err != nil || !passed || strings.Join(steps, " ") != "crash break mend stop" {
		t.Fatalf("the window ended with %v after %q, passed %v", err, steps, passed)
	}
	if d := workbench.Discover(); d.Socket != "" || d.Legacy {
		t.Error("a daemon came back after the stop")
	}
	if typed, err := os.ReadFile(heard); err != nil || string(typed) != "before\nfresh\n" {
		t.Errorf("the agents heard %q, %v", typed, err)
	}
}
