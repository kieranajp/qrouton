package launch

import (
	"bytes"
	"encoding/json"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/hostos"
	"github.com/kieranajp/qrouton/internal/workbench"
)

const echoArgsEnv = "QROUTON_TEST_ECHO_ARGS"

func TestMain(m *testing.M) {
	if os.Getenv(echoArgsEnv) != "" {
		_ = json.NewEncoder(os.Stdout).Encode(os.Args[1:])
		os.Exit(0)
	}
	os.Exit(m.Run())
}

// Catches an escalation that never reaches the supervisor, by the pid it wrote.
func TestOnWindowsSignalSupervisorReachesTheListeningSupervisor(t *testing.T) {
	dir := t.TempDir()
	if err := writePID(dir); err != nil {
		t.Fatal(err)
	}
	SignalSupervisor(dir)
	relaunch, stop, err := listenForRelaunch()
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	for range 2 {
		SignalSupervisor(dir)
		select {
		case <-relaunch:
		case <-time.After(10 * time.Second):
			t.Fatal("the relaunch never arrived")
		}
	}
}

func TestOnWindowsABatchRunnerIsRefused(t *testing.T) {
	shim := filepath.Join(t.TempDir(), "claude.cmd")
	if err := os.WriteFile(shim, []byte("@echo off\r\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	if _, err := runAgent([]string{shim}, os.Environ(), t.TempDir(), nil); !errors.Is(err, ErrBatchRunner) {
		t.Fatalf("a batch runner = %v, want %v", err, ErrBatchRunner)
	}
}

// Catches a hook's Windows paths or JSON being rewritten between Git's shell and
// the qrouton it runs.
func TestOnWindowsAQuotedHookCommandSurvivesGitsShell(t *testing.T) {
	bin, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	handle := workbench.Handle{Socket: `C:\Users\a b\sock\1.sock`, SessionRoot: `C:\work\it's`}
	want := []string{handle.Marshal(), `C:\work\a b`}
	cmd := exec.Command(hostos.PosixTool("sh"), "-c", ShellQuote(bin)+" "+ShellQuote(want[0])+" "+ShellQuote(want[1]))
	cmd.Env = append(os.Environ(), echoArgsEnv+"=1")
	out, err := cmd.Output()
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	if err := json.Unmarshal(out, &got); err != nil || len(got) != 2 || got[0] != want[0] || got[1] != want[1] {
		t.Fatalf("hook received %q (%v), want %q", got, err, want)
	}
	if parsed, err := workbench.ParseHandle(got[0]); err != nil || parsed != handle {
		t.Fatalf("handle = %+v (%v), want %+v", parsed, err, handle)
	}
}

func TestOnWindowsTheShellTreeStopsAtTwoLevels(t *testing.T) {
	dir := t.TempDir()
	if err := os.MkdirAll(filepath.Join(dir, "src", "api", "deep"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(dir, ".qrouton", "prompts"), 0o755); err != nil {
		t.Fatal(err)
	}
	var out bytes.Buffer
	printShellTree(&out, dir)
	if got, want := out.String(), "src\\\n  api\\\n"; got != want {
		t.Fatalf("tree = %q, want %q", got, want)
	}
}
