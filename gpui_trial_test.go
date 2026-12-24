package main

import (
	"bufio"
	"bytes"
	"context"
	"encoding/json"
	"io"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"regexp"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
)

func (fixturePorts) Shell(string) []string {
	return []string{"/bin/sh", "-c", `printf 'shell %s\n' "$$"; export PS1='$ '; exec /bin/sh -i`}
}

const trialBurst = `
i=0
while [ "$i" -lt 300 ]; do
  printf 'small %03d\n' "$i"
  i=$((i + 1))
  sleep 0.006
done
i=0
while [ "$i" -lt 4000 ]; do
  printf 'bulk %04d 0123456789012345678901234567890123456789\n' "$i"
  i=$((i + 1))
done
printf 'last line of burst\n'
exit 7
`

func trialDaemon(t *testing.T, ctx context.Context) string {
	t.Helper()
	socket := fixtureSocket(t)
	for _, slug := range []string{"harbour", "orchard"} {
		root := filepath.Join(filepath.Dir(socket), slug)
		if err := os.Mkdir(root, 0700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(root, "sample.md"), []byte("# Trial notes\n\n"+slug+"\n"), 0600); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(root, "burst.sh"), []byte(trialBurst), 0600); err != nil {
			t.Fatal(err)
		}
		if err := session.WriteManifest(root, session.Manifest{Name: slug, Slug: slug, Mode: session.ModeAssistant}); err != nil {
			t.Fatal(err)
		}
	}
	daemon := exec.CommandContext(ctx, os.Args[0], "-test.run=^TestDaemonHelper$")
	daemon.Env = append(os.Environ(), "QROUTON_TEST_PROCESS=daemon", "QROUTON_TEST_SOCKET="+socket)
	daemon.Stderr = os.Stderr
	daemon.Cancel = func() error { return daemon.Process.Signal(syscall.SIGTERM) }
	daemon.WaitDelay = 5 * time.Second
	stdout, err := daemon.StdoutPipe()
	if err != nil {
		t.Fatal(err)
	}
	if err := daemon.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		_ = daemon.Process.Signal(syscall.SIGTERM)
		if err := daemon.Wait(); err != nil && ctx.Err() == nil {
			t.Error(err)
		}
		if workbench.Answered(socket) || workbench.Answered(workbench.GRPCPath(socket)) {
			t.Error("trial daemon still listening")
		}
	})
	line, err := bufio.NewReader(stdout).ReadString('\n')
	if err != nil || line != "ready\n" {
		t.Fatalf("trial daemon startup: %q, %v", line, err)
	}
	return workbench.GRPCPath(socket)
}

func trialTests(t *testing.T) string {
	t.Helper()
	cmd := exec.CommandContext(t.Context(), "cargo", "test", "--locked", "--test", "workbench", "--no-run", "--message-format=json-render-diagnostics")
	cmd.Dir = "trial"
	cmd.Stderr = os.Stderr
	data, err := cmd.Output()
	if err != nil {
		t.Fatal(err)
	}
	dec := json.NewDecoder(bytes.NewReader(data))
	for dec.More() {
		var artifact struct {
			Target     struct{ Name string }
			Executable string
		}
		if err := dec.Decode(&artifact); err != nil {
			t.Fatal(err)
		}
		if artifact.Target.Name == "workbench" && artifact.Executable != "" {
			return artifact.Executable
		}
	}
	t.Fatal("missing workbench integration binary")
	return ""
}

// A missing integration case or a daemon left listening must fail the trial.
func TestGPUITrial(t *testing.T) {
	mode := os.Getenv("QROUTON_TEST_TRIAL")
	if mode == "" {
		t.Skip("use make trial-check or make trial-run")
	}
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	t.Cleanup(cancel)
	var binary string
	switch mode {
	case "check":
		binary = trialTests(t)
		var stop context.CancelFunc
		ctx, stop = context.WithTimeout(ctx, 90*time.Second)
		t.Cleanup(stop)
	case "run":
		binary = "trial/target/debug/qrouton-gpui"
	default:
		t.Fatalf("unknown trial mode %q", mode)
	}
	t.Setenv("HOME", t.TempDir())
	path := trialDaemon(t, ctx)
	if windows, err := daemonWindows(path); err != nil || windows != 0 {
		t.Fatalf("private workbench handshake = %d windows, %v", windows, err)
	}
	if mode == "run" {
		windows := 1
		if os.Getenv("QROUTON_TRIAL_REPEAT") == "1" {
			windows = 3
		}
		for range windows {
			window := exec.CommandContext(ctx, binary, "--fixture", path)
			window.Stdout, window.Stderr = os.Stdout, os.Stderr
			if err := window.Run(); err != nil {
				t.Fatal(err)
			}
		}
		return
	}

	dir, err := os.MkdirTemp(filepath.Dir(binary), "workbench-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	client := filepath.Join(dir, gpuiName)
	if err := os.Link(binary, client); err != nil {
		t.Fatal(err)
	}
	resolver := `#!/bin/sh
[ "$#" = 1 ] && [ "$1" = --gpui-endpoint ] || exit 1
printf '%s' "$QROUTON_TRIAL_REPLACE.next.grpc"
`
	if err := os.WriteFile(filepath.Join(dir, appName), []byte(resolver), 0700); err != nil {
		t.Fatal(err)
	}
	tests := exec.CommandContext(ctx, client, "--format", "pretty")
	tests.Env = append(os.Environ(), "QROUTON_TRIAL_SOCKET="+path)
	for _, name := range []string{"OTHER", "TERMINALS", "IDLE", "HANDOFF", "RETRY", "REPLACE", "NEXT"} {
		tests.Env = append(tests.Env, "QROUTON_TRIAL_"+name+"="+trialDaemon(t, ctx))
	}
	var result bytes.Buffer
	tests.Stdout, tests.Stderr = io.MultiWriter(os.Stdout, &result), os.Stderr
	if err := tests.Run(); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{
		"incompatible_protocol_stops_before_registration",
		"switching_sessions_leaves_other_clients_on_their_own_views",
		"snapshot_discards_stale_view_updates_but_keeps_sequence_gaps_and_resync",
		"expired_client_gets_a_new_identity_and_keeps_its_session",
		"observer_cannot_drive_and_reopening_keeps_the_same_child",
		"attach_selects_only_loaded_sessions_and_never_starts_an_idle_provider",
		"explicit_takeover_fences_stale_input_and_reopening_observes_the_same_child",
		"retry_during_grace_releases_the_retained_grant_and_resumes_as_observer",
		"replacement_socket_discards_drafts_and_requires_explicit_resume",
		"paced_shell_reaches_the_last_byte_before_exit_and_only_explicit_close_removes_it",
	} {
		if !bytes.Contains(result.Bytes(), []byte("test "+name+" ... ok\n")) {
			t.Errorf("trial integration case did not pass: %s", name)
		}
	}
	if !regexp.MustCompile(`(?m)^test result: ok\. [1-9][0-9]* passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;`).Match(result.Bytes()) {
		t.Fatal("missing or skipped trial integration tests")
	}
}
