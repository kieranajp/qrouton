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
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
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

type trialPorts struct{ fixturePorts }

func (p trialPorts) Agent(req core.AgentRequest) (core.AgentCommand, error) {
	if filepath.Base(req.SessionRoot) != "harbour" {
		return p.fixturePorts.Agent(req)
	}
	handle := workbench.Handle{Socket: req.Socket, SessionRoot: req.SessionRoot}
	return core.AgentCommand{
		RunnerID: "codex",
		Env:      []string{"QROUTON_TRIAL_HANDLE=" + handle.Marshal(), "HOME=" + req.SessionRoot},
		Argv: []string{"/bin/sh", "-c", `
echo "started $$"
"$1" -test.run=^TestTrialActivity$ || exit 1
while read -r line; do
  if [ "$line" = "review" ]; then QROUTON_TRIAL_REVIEW=1 "$1" -test.run=^TestTrialActivity$; fi
  echo "child $$ received $line"
done`, "provider", os.Args[0]},
	}, nil
}

func TestTrialActivity(t *testing.T) {
	value := os.Getenv("QROUTON_TRIAL_HANDLE")
	if value == "" {
		t.Skip("only runs inside the private trial provider")
	}
	handle, err := workbench.ParseHandle(value)
	if err != nil {
		t.Fatal(err)
	}
	ctx := t.Context()
	open := func(opts workbench.WindowOptions) {
		opts.Cwd = handle.SessionRoot
		if _, err := handle.WindowHost().Open(ctx, opts); err != nil {
			t.Fatal(err)
		}
	}
	if os.Getenv("QROUTON_TRIAL_REVIEW") == "1" {
		open(workbench.WindowOptions{Kind: workbench.KindDocument, Select: true,
			Label: "Review", Content: "Check retry handling before merging."})
		return
	}
	if err := handle.RunnerGeneration(ctx, "codex", 1); err != nil {
		t.Fatal(err)
	}
	for _, event := range []workbench.DelegatedLifecycleRequest{
		{ID: "refunds", Type: "qrouton-implementation-lead", TaskName: "/root/refunds"},
		{ID: "retry", ParentID: "refunds", Type: "test-verifier", TaskName: "/root/refunds/retry"},
	} {
		event.Provider, event.Generation, event.Kind, event.Timestamp = "codex", 1, workbench.LifecycleStart, time.Now()
		if err := handle.DelegatedLifecycle(ctx, event); err != nil {
			t.Fatal(err)
		}
	}
	diff, err := os.ReadFile(filepath.Join(handle.SessionRoot, "refund.diff"))
	if err != nil {
		t.Fatal(err)
	}
	open(workbench.WindowOptions{Kind: workbench.KindDocument, Label: "Refund changes",
		Format: workbench.FormatDiff, Content: string(diff)})
	open(workbench.WindowOptions{Kind: workbench.KindTerminal, Label: "Refund tests", Icon: workbench.IconCommand,
		Command: []string{"/bin/sh", "-c", `printf 'Testing refund retries…\n'; sleep 1; printf 'FAIL concurrent requests\n  expected 1 refund, saw 2\n'; exit 7`}})
}

func trialWorkbench(t *testing.T) string {
	t.Helper()
	socket := fixtureSocket(t)
	cfg := &config.Config{Root: filepath.Dir(socket), Welcomed: true}
	harbour := filepath.Join(cfg.Root, "harbour")
	orchard := filepath.Join(cfg.Root, "orchard")
	write := func(path, text string) {
		t.Helper()
		if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(text), 0600); err != nil {
			t.Fatal(err)
		}
	}
	write(filepath.Join(harbour, "burst.sh"), trialBurst)
	write(filepath.Join(orchard, "burst.sh"), trialBurst)
	write(sessionpaths.Brief(harbour), "A delayed payment response can trigger a second refund. Keep one receipt per request and test concurrent retries.")
	write(filepath.Join(sessionpaths.Thoughts(harbour), "research", "R1-retries.md"), `# Refund retries

The client retries a timeout with the original request ID. The payment gateway creates a separate refund for each call.

## Decision

Store the first receipt by request ID. A retry should return that receipt.
`)
	write(filepath.Join(sessionpaths.Thoughts(harbour), "plans", "P1-refunds.md"), `# Prevent duplicate refunds

Return the first receipt when a request ID repeats.

## Verify

- [x] Replay a completed refund
- [ ] Run two requests concurrently
- [ ] Check that different request IDs remain independent
`)
	const branch = "fix/refund-retries"
	billing := filepath.Join(sessionpaths.Src(harbour), "billing")
	git := func(dir string, args ...string) string {
		t.Helper()
		cmd := exec.CommandContext(t.Context(), "git", append([]string{"-c", "user.email=trial@example.test", "-c", "user.name=Trial"}, args...)...)
		cmd.Dir = dir
		cmd.Env = []string{"HOME=" + cfg.Root, "GIT_CONFIG_NOSYSTEM=1", "PATH=" + os.Getenv("PATH")}
		output, err := cmd.CombinedOutput()
		if err != nil {
			t.Fatalf("git %v: %s (%v)", args, output, err)
		}
		return string(output)
	}
	const before = "func Refund(id string) Receipt {\n\treturn gateway.Refund(id)\n}\n"
	write(filepath.Join(billing, "refund.go"), before)
	git(billing, "init", "-b", branch)
	git(billing, "add", "refund.go")
	git(billing, "commit", "-m", "Handle refunds")
	git(billing, "update-ref", "refs/remotes/origin/main", "HEAD")
	write(filepath.Join(billing, "refund.go"), `func Refund(id string) Receipt {
	if receipt, ok := receipts.Lookup(id); ok {
		return receipt
	}
	receipt := gateway.Refund(id)
	receipts.Save(id, receipt)
	return receipt
}
`)
	git(billing, "commit", "-am", "Reuse the receipt on a retry")
	write(filepath.Join(harbour, "refund.diff"), git(billing, "diff", "origin/main...HEAD"))
	gateway := filepath.Join(sessionpaths.Src(harbour), "gateway")
	write(filepath.Join(gateway, "README.md"), "# Payment gateway\nEach call creates one refund.\n")
	git(gateway, "init", "-b", "main")
	git(gateway, "add", "README.md")
	git(gateway, "commit", "-m", "Describe the gateway")
	git(gateway, "checkout", "--detach")
	if err := session.WriteManifest(harbour, session.Manifest{
		Slug: "harbour", Name: "Prevent duplicate refunds in Harbour", Runner: "codex", Mode: session.ModeRPI,
		Summary: session.Summary{Text: "Repeated requests now reuse the first receipt. Concurrent refunds still fail.", Stage: "implement", At: time.Now()},
		Repos: []session.ManifestRepo{
			{Org: "harbour", Name: "billing", Role: session.RepoRoleEditing, WorktreePath: "src/billing", Branch: branch, DefaultBranch: "main"},
			{Org: "harbour", Name: "gateway", Role: session.RepoRoleReference, WorktreePath: "src/gateway", Revision: strings.TrimSpace(git(gateway, "rev-parse", "HEAD"))},
		},
	}); err != nil {
		t.Fatal(err)
	}
	write(sessionpaths.Brief(orchard), "Keep line items and totals together on the last invoice page.")
	if err := session.WriteManifest(orchard, session.Manifest{Slug: "orchard", Name: "Invoice PDF layout in Orchard", Mode: session.ModeAssistant}); err != nil {
		t.Fatal(err)
	}
	ports := trialPorts{fixturePorts{workbenchPorts{cfg: cfg}}}
	server, err := api.Start(core.Options{Root: cfg.Root, Config: cfg, Launcher: ports}, socket, "trial")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(server.Close)
	path := workbench.GRPCPath(socket)
	if err := server.ServeUnix(path); err != nil {
		t.Fatal(err)
	}
	return path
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
	var path string
	if mode == "run" {
		path = trialWorkbench(t)
	} else {
		path = trialDaemon(t, ctx)
	}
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
	for _, name := range []string{"TREE", "TABS", "DOCUMENT", "BACKGROUND"} {
		tests.Env = append(tests.Env, "QROUTON_TRIAL_"+name+"="+trialWorkbench(t))
	}
	var result bytes.Buffer
	tests.Stdout, tests.Stderr = io.MultiWriter(os.Stdout, &result), os.Stderr
	if err := tests.Run(); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{
		"incompatible_protocol_stops_before_registration",
		"nested_agent_activity_and_repository_roles_survive_a_snapshot",
		"two_views_share_tab_order_and_close_but_keep_their_own_selection",
		"ordered_document_updates_keep_per_client_positions_and_ignore_late_content",
		"background_failure_and_review_keep_provider_focus_but_never_redirect_shell_input",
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
