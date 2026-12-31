package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"image"
	"image/color"
	"image/png"
	"io"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"regexp"
	"runtime"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/agentevent"
	"github.com/kieranajp/qrouton/internal/api"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/gittest"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

func (fixturePorts) Shell(string) []string {
	return []string{"/bin/sh", "-c", `printf 'shell %s\n' "$$"; export PS1='$ '; exec /bin/sh -i`}
}

const burstScript = `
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

func gpuiDaemon(t *testing.T, ctx context.Context) string {
	t.Helper()
	socket := fixtureSocket(t)
	for _, slug := range []string{"harbour", "orchard"} {
		root := filepath.Join(filepath.Dir(socket), slug)
		if err := os.Mkdir(root, 0700); err != nil {
			t.Fatal(err)
		}
		if err := session.WriteManifest(root, session.Manifest{Name: slug, Slug: slug, Mode: session.ModeAssistant}); err != nil {
			t.Fatal(err)
		}
	}
	t.Cleanup(func() {
		if workbench.Answered(socket) || workbench.Answered(workbench.GRPCPath(socket)) {
			t.Error("GPUI daemon still listening")
		}
	})
	if _, line := startFixtureProcess(t, ctx, socket, "daemon"); line != "ready" {
		t.Fatalf("GPUI daemon startup: %q", line)
	}
	return workbench.GRPCPath(socket)
}

type gpuiPorts struct{ fixturePorts }

func (p gpuiPorts) Agent(req core.AgentRequest) (core.AgentCommand, error) {
	if filepath.Base(req.SessionRoot) != "harbour" {
		return p.fixturePorts.Agent(req)
	}
	handle := workbench.Handle{Socket: req.Socket, SessionRoot: req.SessionRoot}
	if err := os.WriteFile(filepath.Join(handle.SessionRoot, "provider-socket"), []byte(handle.Socket), 0600); err != nil {
		return core.AgentCommand{}, err
	}
	return core.AgentCommand{
		RunnerID: "codex",
		Env:      []string{"QROUTON_GPUI_HANDLE=" + handle.Marshal(), "HOME=" + req.SessionRoot},
		Argv: []string{"/bin/sh", "-c", `
echo "started $$"
"$1" -test.run=^TestGPUIActivity$ || exit 1
while read -r line; do
  if [ "$line" = "gallery" ]; then QROUTON_GPUI_GALLERY=1 "$1" -test.run=^TestGPUIActivity$; fi
  if [ "$line" = "ask" ]; then QROUTON_GPUI_ASK=1 "$1" -test.run=^TestGPUIActivity$; fi
  if [ "$line" = "review" ]; then QROUTON_GPUI_REVIEW=1 "$1" -test.run=^TestGPUIActivity$; fi
  case "$line" in
    *"thoughts/shared/specs/S1-refunds.md"*) printf '%s\n' "$line" >>"$HOME/spec-notices" ;;
    *"thoughts/shared/audits/A1-retries.md"*|*"thoughts/shared/todos/T1-launch.md"*) printf '%s\n' "$line" >>"$HOME/other-notices" ;;
  esac
  echo "child $$ received $line"
done`, "provider", os.Args[0]},
	}, nil
}

func TestGPUIActivity(t *testing.T) {
	value := os.Getenv("QROUTON_GPUI_HANDLE")
	if value == "" {
		t.Skip("only runs inside the private GPUI provider")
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
	if os.Getenv("QROUTON_GPUI_NOTIFY") == "1" {
		server := exec.CommandContext(ctx, os.Args[0], launch.InternalCommand, launch.MCPSubcommand,
			"--"+launch.SessionRootFlag, handle.SessionRoot, "--"+launch.EditorJSONFlag, launch.EditorCommand{}.Marshal(),
			"--"+launch.WorkbenchJSONFlag, handle.Marshal())
		server.Env = append(os.Environ(), runMainEnvVar+"=1")
		agent, err := mcp.NewClient(&mcp.Implementation{Name: "chime"}, nil).Connect(ctx, &mcp.CommandTransport{Command: server}, nil)
		if err != nil {
			t.Fatal(err)
		}
		defer agent.Close()
		result, err := agent.CallTool(ctx, &mcp.CallToolParams{Name: "notify", Arguments: map[string]any{"message": "Still going."}})
		if err != nil || result.IsError {
			t.Fatalf("notify: %v %v", result, err)
		}
		return
	}
	if os.Getenv("QROUTON_GPUI_CHIME") == "1" {
		if err := handle.RunnerGeneration(ctx, "claude", 1); err != nil {
			t.Fatal(err)
		}
		return
	}
	if os.Getenv("QROUTON_GPUI_GALLERY") == "1" {
		var assets []workbench.AssetRef
		for _, name := range []string{"portrait.png", "landscape.png", "portrait.png", "broken.png", "printing.mp4"} {
			assets = append(assets, workbench.AssetRef{Source: name})
		}
		open(workbench.WindowOptions{Kind: workbench.KindDocument, Label: "GPUI critique", Select: true, Format: workbench.FormatAssets, Assets: assets})
		return
	}
	if os.Getenv("QROUTON_GPUI_ASK") == "1" {
		open(workbench.WindowOptions{Kind: workbench.KindTerminal, Label: "Migration", Icon: workbench.IconCommand,
			Command: []string{"/bin/sh", "-c", `printf 'Apply it? '; while read -r line && [ "$line" != done ]; do echo "answered $line"; done`}})
		return
	}
	if os.Getenv("QROUTON_GPUI_REVIEW") == "1" {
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

type chimePorts struct{ fixturePorts }

// Agent starts a turn for each line typed, and ends it once a file named "end" appears.
// The line "notify" calls that tool instead, and works on.
func (chimePorts) Agent(req core.AgentRequest) (core.AgentCommand, error) {
	handle := workbench.Handle{Socket: req.Socket, SessionRoot: req.SessionRoot}
	return core.AgentCommand{
		RunnerID: "claude",
		Env: []string{"QROUTON_GPUI_HANDLE=" + handle.Marshal(), "QROUTON_GPUI_CHIME=1", "HOME=" + req.SessionRoot,
			agentevent.WorkbenchEnvVar + "=" + handle.Marshal(), agentevent.GenerationEnvVar + "=1", agentevent.ProviderEnvVar + "=claude"},
		Argv: []string{"/bin/sh", "-c", `
"$1" -test.run=^TestGPUIActivity$ || exit 1
hook() { printf '%s' "$1" | ` + runMainEnvVar + `=1 "$0" ` + launch.InternalCommand + ` ` + launch.AgentEventSubcommand + `; }
echo "started $$"
turn=0
while read -r line; do
  turn=$((turn + 1))
  hook '{"hook_event_name":"UserPromptSubmit","session_id":"chime","prompt":"go"}'
  while [ ! -e "$HOME/end" ]; do sleep 0.01; done
  rm "$HOME/end"
  case "$line" in
    notify) QROUTON_GPUI_NOTIFY=1 "$0" -test.run=^TestGPUIActivity$ || exit 1 ;;
    ask) hook '{"hook_event_name":"PreToolUse","session_id":"chime","tool_name":"AskUserQuestion","tool_use_id":"ask-'$turn'","tool_input":{}}' ;;
    *) hook '{"hook_event_name":"Stop","session_id":"chime","last_assistant_message":"Done."}' ;;
  esac
done`, os.Args[0], os.Args[0]},
	}, nil
}

func gpuiChimes(t *testing.T) string {
	t.Helper()
	socket := fixtureSocket(t)
	cfg := &config.Config{Root: filepath.Dir(socket), Welcomed: true, ThoughtsPlacementChecked: true}
	for _, slug := range []string{"harbour", "orchard"} {
		root := filepath.Join(cfg.Root, slug)
		if err := os.Mkdir(root, 0700); err != nil {
			t.Fatal(err)
		}
		if err := session.WriteManifest(root, session.Manifest{Name: slug, Slug: slug, Runner: "claude", Mode: session.ModeAssistant}); err != nil {
			t.Fatal(err)
		}
	}
	// Enough documents on screen that a chime overtakes the state it is for.
	research := filepath.Join(sessionpaths.Thoughts(filepath.Join(cfg.Root, "orchard")), "research")
	if err := os.MkdirAll(research, 0700); err != nil {
		t.Fatal(err)
	}
	for i := range 600 {
		if err := os.WriteFile(filepath.Join(research, "R"+strconv.Itoa(i+1)+"-notes.md"), []byte("# Notes\n"), 0600); err != nil {
			t.Fatal(err)
		}
	}
	server, err := api.Start(core.Options{Root: cfg.Root, Config: cfg, Launcher: chimePorts{fixturePorts{workbenchPorts{cfg: cfg}}}}, socket, "fixture")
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

const screensAudit = `---
kind: audit
target: harbour desktop
sections: [Dashboard, Settings, Menus, Printing]
fields: [Expected, Actual]
---

# Screens against their boards

## Summary

Three screens compared with their boards. F3 matters most: the dashboard hides the question.

## Dashboard

### F1 — Refund count is one line too low

Expected: the count beside the heading
Actual: the count under the heading
Impact: low

Triage:

### F2 — Row spacing differs

Expected: rows touch
Actual: a 4 px gap

Triage:

### F3 — Waiting block leaves out the question

Locations: src/billing/refund.go:2
Expected: the question the agent asked
Actual: the words "Needs you"
Impact: high
Confidence: high

Triage:

## Settings

None.

## Menus

### F4 — Copy path has no icon

Expected: the copy icon
Actual: text alone
Impact: medium

Triage:

### F4 — Quit sits above Settings

Expected: Quit last
Actual: Quit first
Impact: high

Triage:
`

func gpuiWorkbench(t *testing.T, demo bool) string {
	t.Helper()
	socket := fixtureSocket(t)
	cfg := &config.Config{Root: filepath.Dir(socket), Welcomed: true, ThoughtsPlacementChecked: true}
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
	for name, size := range map[string]image.Point{"portrait.png": {595, 842}, "landscape.png": {1000, 460}} {
		img := image.NewRGBA(image.Rectangle{Max: size})
		for y := 0; y < size.Y; y++ {
			for x := 0; x < size.X; x++ {
				img.SetRGBA(x, y, color.RGBA{R: uint8(255 * x / size.X), G: uint8(255 * y / size.Y), B: 170, A: 255})
			}
		}
		var pngData bytes.Buffer
		if err := png.Encode(&pngData, img); err != nil {
			t.Fatal(err)
		}
		write(filepath.Join(harbour, name), pngData.String())
	}
	write(filepath.Join(harbour, "broken.png"), "unreadable image")
	// Stands in for an editor: it notes what it was asked to open, then waits like one.
	editor := filepath.Join(cfg.Root, "editor")
	if err := os.WriteFile(editor, []byte("#!/bin/sh\necho \"$*\" >>\"$0.log\"\nexec cat\n"), 0700); err != nil {
		t.Fatal(err)
	}
	cfg.Editor = []string{editor, "+{line}", "{path}"}
	video := filepath.Join(harbour, "printing.mp4")
	write(video, "video fixture")
	if demo {
		if _, err := exec.LookPath("ffmpeg"); err == nil {
			if err := exec.CommandContext(t.Context(), "ffmpeg", "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc2=s=320x240:d=2", "-c:v", "mpeg4", video).Run(); err != nil {
				t.Log(err)
			}
		}
		write(filepath.Join(harbour, "burst.sh"), burstScript)
		write(filepath.Join(orchard, "burst.sh"), burstScript)
		write(filepath.Join(sessionpaths.Thoughts(harbour), "audits", "A2-screens.md"), screensAudit)
	}
	write(sessionpaths.Brief(harbour), "A delayed payment response can trigger a second refund. Keep one receipt per request and test concurrent retries.")
	write(filepath.Join(sessionpaths.Thoughts(harbour), "research", "R1-retries.md"), `# Refund retries

The client retries a timeout with the original request ID. The payment gateway creates a separate refund for each call.

## Decision

Store the first receipt by request ID. A retry should return that receipt.

`+"```d2\nclient -> gateway: request\n```\n")
	write(filepath.Join(sessionpaths.Thoughts(harbour), "plans", "P1-refunds.md"), `# Prevent duplicate refunds

Return the first receipt when a request ID repeats.

## Verify

- [x] Replay a completed refund
- [ ] Run two requests concurrently
- [ ] Check that different request IDs remain independent
`)
	write(filepath.Join(sessionpaths.Thoughts(harbour), "specs", "S1-refunds.md"), `# Refund requests

## Open questions

### Q1 — When should a receipt expire?

- A. After seven days
- B. Keep every receipt

Answer:
`)
	write(filepath.Join(sessionpaths.Thoughts(harbour), "audits", "A1-retries.md"), `# Refund audit

## Duplicated behaviour or facts

### F1 — Duplicate receipt checks

Triage:
`)
	write(filepath.Join(sessionpaths.Thoughts(harbour), "todos", "T1-launch.md"), "# Ship refunds\n\n- [ ] Turn on retries in staging\n")
	const branch = "fix/refund-retries"
	billing := filepath.Join(sessionpaths.Src(harbour), "billing")
	git := func(dir string, args ...string) string {
		t.Helper()
		cmd := exec.CommandContext(t.Context(), "git", append([]string{"-c", "user.email=fixture@example.test", "-c", "user.name=Fixture"}, args...)...)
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
	ports := gpuiPorts{fixturePorts{workbenchPorts{cfg: cfg}}}
	server, err := api.Start(core.Options{Root: cfg.Root, Config: cfg, Launcher: ports}, socket, "fixture")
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

func gpuiTestBinary(t *testing.T, name string) string {
	t.Helper()
	cmd := exec.CommandContext(t.Context(), "cargo", "test", "--locked", "--test", name, "--no-run", "--message-format=json-render-diagnostics")
	cmd.Dir = "desktop"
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
		if artifact.Target.Name == name && artifact.Executable != "" {
			return artifact.Executable
		}
	}
	t.Fatalf("missing %s integration binary", name)
	return ""
}

// A missing integration case or a daemon left listening must fail the test.
func TestGPUIIntegration(t *testing.T) {
	mode := os.Getenv("QROUTON_TEST_GPUI")
	if mode == "" {
		t.Skip("use make window-check or make window-run")
	}
	ctx, cancel := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	t.Cleanup(cancel)
	var binary string
	switch mode {
	case "check":
		binary = gpuiTestBinary(t, "workbench")
		var stop context.CancelFunc
		ctx, stop = context.WithTimeout(ctx, 180*time.Second)
		t.Cleanup(stop)
	case "run":
		binary = "desktop/target/debug/qrouton-window"
	default:
		t.Fatalf("unknown GPUI mode %q", mode)
	}
	t.Setenv("HOME", t.TempDir())
	for _, key := range []string{"XDG_CONFIG_HOME", "XDG_CACHE_HOME", "GH_CONFIG_DIR"} {
		t.Setenv(key, t.TempDir())
	}
	for _, key := range []string{"GITHUB_TOKEN", "GH_TOKEN", "CODEX_API_KEY", "CODEX_ACCESS_TOKEN", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY", "CLAUDE_CODE_OAUTH_TOKEN", "QROUTON_ROOT", "QROUTON_ORGS"} {
		t.Setenv(key, "")
	}
	// gh can answer from the system keyring whatever its folder is, and these daemons can create issues.
	tools := t.TempDir()
	if err := os.WriteFile(filepath.Join(tools, "gh"), []byte("#!/bin/sh\nexit 1\n"), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", tools+string(os.PathListSeparator)+os.Getenv("PATH"))
	if _, err := github.TokenContext(ctx); !errors.Is(err, github.ErrNoToken) {
		t.Fatal("the test daemons could find a GitHub token")
	}
	var path string
	if mode == "run" {
		path = gpuiWorkbench(t, true)
	} else {
		path = gpuiDaemon(t, ctx)
	}
	if windows, err := daemonWindows(path); err != nil || windows != 0 {
		t.Fatalf("private workbench handshake = %d windows, %v", windows, err)
	}
	if mode == "run" {
		windows := 1
		if os.Getenv("QROUTON_GPUI_REPEAT") == "1" {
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
	client := filepath.Join(dir, windowName)
	if err := os.Link(binary, client); err != nil {
		t.Fatal(err)
	}
	resolver := `#!/bin/sh
[ "$#" = 1 ] && [ "$1" = --window-endpoint ] || exit 1
printf '%s' "$QROUTON_GPUI_REPLACE.next.grpc"
`
	if err := os.WriteFile(filepath.Join(dir, appName), []byte(resolver), 0700); err != nil {
		t.Fatal(err)
	}
	const settings = "settings_preserves_cross_page_drafts_and_close_focus_while_managing_profiles_and_targeting_login"
	// The player is replaced for every test, so none can make a sound.
	player := t.TempDir()
	if err := os.WriteFile(filepath.Join(player, "canberra-gtk-play"), []byte("#!/bin/sh\necho \"$*\" >>\"${QROUTON_GPUI_PLAYED:-/dev/null}\"\n"), 0700); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", player+string(os.PathListSeparator)+os.Getenv("PATH"))
	// It sits out the daemon's whole reconnect grace, so it overlaps everything else.
	const expired = "expired_client_gets_a_new_identity_and_keeps_its_session"
	var expiredOut bytes.Buffer
	expiry := exec.CommandContext(ctx, client, "--format", "pretty", "--exact", expired)
	expiry.Env = append(os.Environ(), "QROUTON_GPUI_SOCKET="+gpuiDaemon(t, ctx))
	expiry.Stdout, expiry.Stderr = &expiredOut, os.Stderr
	if err := expiry.Start(); err != nil {
		t.Fatal(err)
	}
	expiryDone := make(chan error, 1)
	go func() { expiryDone <- expiry.Wait() }()
	t.Cleanup(func() { _ = expiry.Process.Kill() })
	t.Run("remote", func(t *testing.T) { gpuiRemote(t, ctx, binary) })
	t.Run("round trip", func(t *testing.T) { gpuiRoundTrip(t, ctx, binary) })
	var result bytes.Buffer
	apart := []string{"--skip", expired}
	alone := func(name string, env ...string) {
		t.Helper()
		apart = append(apart, "--skip", name)
		cmd := exec.CommandContext(ctx, client, "--format", "pretty", "--exact", name)
		cmd.Env = append(os.Environ(), env...)
		cmd.Stdout, cmd.Stderr = io.MultiWriter(os.Stdout, &result), os.Stderr
		if err := cmd.Run(); err != nil {
			t.Fatal(err)
		}
	}
	// The first-run and Settings fixtures write the same disposable config.
	alone(settings, "QROUTON_GPUI_SETTINGS="+gpuiSettings(t))
	var chimes []string
	if runtime.GOOS == "linux" {
		chimes = []string{
			"a_turn_that_finishes_off_screen_plays_the_finished_sound_once",
			"a_question_asked_off_screen_plays_the_needs_you_sound_once",
			"an_agent_that_calls_notify_off_screen_plays_the_needs_you_sound_once",
		}
	}
	for _, name := range chimes {
		alone(name, "QROUTON_GPUI_CHIMES="+gpuiChimes(t), "QROUTON_GPUI_PLAYED="+filepath.Join(t.TempDir(), "played"))
	}
	tests := exec.CommandContext(ctx, client, append([]string{"--format", "pretty", "--skip", gpuiRemotePrefix}, apart...)...)
	tests.Env = append(os.Environ(), "QROUTON_GPUI_SOCKET="+path)
	for _, name := range []string{"OTHER", "SCALE", "VANISHED", "TERMINALS", "IDLE", "HANDOFF", "FOCUS", "RETRY", "REPLACE", "NEXT", "SESSION"} {
		endpoint := gpuiDaemon(t, ctx)
		if name == "TERMINALS" {
			script := filepath.Join(filepath.Dir(endpoint), "orchard", "burst.sh")
			if err := os.WriteFile(script, []byte(burstScript), 0600); err != nil {
				t.Fatal(err)
			}
		}
		tests.Env = append(tests.Env, "QROUTON_GPUI_"+name+"="+endpoint)
	}
	for _, name := range []string{"TREE", "TABS", "DOCUMENT", "BACKGROUND", "ANSWERS", "DRAW", "GALLERY", "DECK", "COMMAND", "REPORT", "LOCATION"} {
		endpoint := gpuiWorkbench(t, false)
		if name == "BACKGROUND" {
			pid := sessionpaths.AgentPID(filepath.Join(filepath.Dir(endpoint), "orchard"))
			if err := os.WriteFile(pid, []byte(strconv.Itoa(os.Getpid())), 0600); err != nil {
				t.Fatal(err)
			}
		}
		tests.Env = append(tests.Env, "QROUTON_GPUI_"+name+"="+endpoint)
	}
	tests.Env = append(tests.Env, gpuiSaves(t)...)
	tests.Env = append(tests.Env, "QROUTON_GPUI_CLEANUP="+gpuiCleanup(t))
	tests.Env = append(tests.Env, "QROUTON_GPUI_MOVE="+gpuiSettings(t, "jetty", "lantern"))
	t.Setenv(fixtureReleaseEnv, "1")
	tests.Env = append(tests.Env, "QROUTON_GPUI_UPDATES="+gpuiDaemon(t, ctx))
	tests.Env = append(tests.Env, "QROUTON_GPUI_PICK="+gpuiSetup(t))
	tests.Env = append(tests.Env, "QROUTON_GPUI_SETUP="+gpuiSetup(t))
	tests.Stdout, tests.Stderr = io.MultiWriter(os.Stdout, &result), os.Stderr
	if err := tests.Run(); err != nil {
		t.Fatal(err)
	}
	if err := <-expiryDone; err != nil {
		t.Fatalf("%v\n%s", err, &expiredOut)
	}
	result.Write(expiredOut.Bytes())
	for _, name := range append(append(chimes, gpuiSaveCases...),
		"incompatible_protocol_stops_before_registration",
		"a_release_reaches_a_connected_window_and_one_that_reconnects",
		"a_window_opens_on_its_session_and_an_unknown_one_opens_the_dashboard",
		"first_run_ticket_ownership_empty_draft_refusal_clone_retry_roles_and_cleanup",
		"picker_enter_replaces_query_and_retains_role_after_resize",
		"dragging_a_session_asks_the_daemon_to_move_it",
		"clean_up_after_a_failed_check_spares_files_it_then_finds",
		settings,
		"vanished_tab_keeps_provider_writable",
		"a_clicked_command_takes_the_keyboard_and_overview_gives_it_back",
		"a_location_opens_the_editor_at_its_line",
		"a_queued_bug_report_can_be_read_and_cancelled",
		"zoom_is_private_and_keeps_the_same_provider_grant",
		"nested_agent_activity_and_repository_roles_survive_a_snapshot",
		"two_views_share_tab_order_and_close_but_keep_their_own_selection",
		"ordered_document_updates_keep_per_client_positions_and_ignore_late_content",
		"gallery_updates_host_without_selecting_another_view_and_reopens_with_fresh_pixels",
		"concurrent_review_preserves_drafts_rejects_stale_saves_and_sends_only_with_control",
		"diagram_replies_and_visible_lines_expire_with_their_request_and_epoch",
		"deck_media_checks_type_size_path_and_deck_flag",
		"background_failure_and_review_keep_provider_focus_but_never_redirect_shell_input",
		"switching_sessions_leaves_other_clients_on_their_own_views",
		"snapshot_discards_stale_view_updates_but_keeps_sequence_gaps_and_resync",
		expired,
		"raw_socket_arguments_cannot_open_an_unlaunched_desktop",
		"ordinary_input_takes_control_once_and_fences_old_bursts_on_the_same_child",
		"dashboard_leaves_saved_sessions_unloaded_until_selected",
		"switching_focus_keeps_both_visible_grants_and_sizes_until_takeover_or_hide",
		"closing_a_second_window_returns_control_without_restarting_the_provider",
		"retry_during_grace_releases_the_retained_grant_and_resumes_as_observer",
		"replacement_socket_discards_drafts_and_requires_explicit_resume",
		"paced_shell_reaches_the_last_byte_before_exit_and_only_explicit_close_removes_it",
	) {
		if !bytes.Contains(result.Bytes(), []byte("test "+name+" ... ok\n")) {
			t.Errorf("GPUI integration case did not pass: %s", name)
		}
	}
	if !regexp.MustCompile(`(?m)^test result: ok\. [1-9][0-9]* passed; 0 failed; 0 ignored; 0 measured; ` + strconv.Itoa(len(apart)/2+gpuiRemoteCases) + ` filtered out;`).Match(result.Bytes()) {
		t.Fatal("missing or skipped GPUI integration tests")
	}
}

// gpuiSaves gives each case its own daemon, so their documents and rewrites stay apart.
func gpuiSaves(t *testing.T) []string {
	t.Helper()
	var env []string
	for _, item := range []string{"BESIDE", "SAME"} {
		for _, kind := range []string{"todo", "audit", "spec"} {
			env = append(env, "QROUTON_GPUI_"+item+"_"+kind+"="+gpuiWorkbench(t, false))
		}
	}
	for _, item := range []string{"REOPEN", "WINDOWS", "DROPPED"} {
		env = append(env, "QROUTON_GPUI_"+item+"_todo="+gpuiWorkbench(t, false))
	}
	return env
}

var gpuiSaveCases = []string{
	"saves::a_todo_note_and_an_agents_edit_both_reach_the_file",
	"saves::a_triage_note_and_an_agents_edit_both_reach_the_file",
	"saves::an_answer_and_an_agents_edit_both_reach_the_file",
	"saves::a_todo_the_agent_changed_keeps_its_text_and_the_note",
	"saves::a_finding_the_agent_changed_keeps_its_text_and_the_note",
	"saves::a_question_the_agent_changed_keeps_its_text_and_the_answer",
	"saves::a_reopened_todo_is_saved_as_open_and_keeps_its_note",
	"saves::two_windows_answer_one_document_without_losing_either",
	"saves::a_note_outlives_a_dropped_connection",
}

// TestGPUISaves runs only the saving cases, for repeating them with -count.
func TestGPUISaves(t *testing.T) {
	if os.Getenv("QROUTON_TEST_GPUI") != "saves" {
		t.Skip("set QROUTON_TEST_GPUI=saves")
	}
	binary := gpuiTestBinary(t, "workbench")
	t.Setenv("HOME", t.TempDir())
	for _, key := range []string{"XDG_CONFIG_HOME", "XDG_CACHE_HOME", "GH_CONFIG_DIR"} {
		t.Setenv(key, t.TempDir())
	}
	ctx, stop := context.WithTimeout(t.Context(), 90*time.Second)
	defer stop()
	tests := exec.CommandContext(ctx, binary, append([]string{"--format", "pretty", "--nocapture", "--exact"}, gpuiSaveCases...)...)
	tests.Env = append(os.Environ(), gpuiSaves(t)...)
	tests.Stdout, tests.Stderr = os.Stdout, os.Stderr
	if err := tests.Run(); err != nil {
		t.Fatal(err)
	}
}

const (
	gpuiRemotePrefix = "remote_window_"
	gpuiRemoteCases  = 3
)

// gpuiRemote runs the client against a far side behind the real ssh. Its cleanup
// catches a hold or an ssh that outlives its window, however the window ends.
func gpuiRemote(t *testing.T, ctx context.Context, binary string) {
	needsSession(t)
	f := newConnector(t)
	f.start(t)
	link, err := workbench.NewLinkFiles(1, farHost)
	if err != nil {
		t.Fatal(err)
	}
	dir, err := os.MkdirTemp(filepath.Dir(binary), "remote-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	client := filepath.Join(dir, windowName)
	if err := os.Link(binary, client); err != nil {
		t.Fatal(err)
	}
	launcher := "#!/bin/sh\n[ \"$1\" = " + connectName + " ] || { echo \"$*\" >> \"$0.wrong\"; exit 1; }\nexec " + strconv.Quote(f.ports.bin) + " \"$@\"\n"
	if err := os.WriteFile(filepath.Join(dir, appName), []byte(launcher), 0o700); err != nil {
		t.Fatal(err)
	}
	start := func(name string) (*exec.Cmd, *lockedBuffer) {
		cmd, out := exec.CommandContext(ctx, client, "--format", "pretty", "--nocapture", "--exact", name), &lockedBuffer{}
		cmd.Env = append(os.Environ(), "QROUTON_GPUI_REMOTE="+link.Data, "QROUTON_GPUI_SSHS="+f.path("sshs"))
		cmd.Stdout, cmd.Stderr = out, out
		if err := cmd.Start(); err != nil {
			t.Fatal(err)
		}
		return cmd, out
	}
	const resumes = gpuiRemotePrefix + "resumes_the_same_terminal_after_its_ssh_dies"
	cmd, out := start(resumes)
	if err := cmd.Wait(); err != nil || !strings.Contains(out.String(), "test result: ok. 1 passed") {
		t.Fatalf("%s: %v\n%s", resumes, err, out)
	}
	f.nothingLeft(t)
	cmd, out = start(gpuiRemotePrefix + "waits_to_be_killed")
	eventually(t, "a window to hold the link", func() bool { return strings.Contains(out.String(), "\nholding") })
	if err := cmd.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	_ = cmd.Wait()
	f.nothingLeft(t)
	if wrong, err := os.ReadFile(filepath.Join(dir, appName+".wrong")); err == nil {
		t.Fatalf("a remote window asked its launcher for %q", wrong)
	}
}

// gpuiRoundTrip swaps windows between two machines twice, each with its own daemon,
// sockets and agent. It catches a swap that restarts the agent it leaves or comes
// back to, one that opens the wrong machine's sessions, and anything left behind.
func gpuiRoundTrip(t *testing.T, ctx context.Context, binary string) {
	needsSession(t)
	forge := newConnector(t)
	forge.start(t)
	farPid := forge.pid(t)
	near := connector{&far{install: newInstall(t), dir: forge.dir}}
	near.save(t, &config.Config{Root: near.root, Welcomed: true, Launch: map[string][]string{"codex": {forge.path("echoes")}}})
	near.start(t)
	nearPid := near.pid(t)
	dir, err := os.MkdirTemp(filepath.Dir(binary), "trip-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	link, err := workbench.NewLinkFiles(1, farHost)
	if err != nil {
		t.Fatal(err)
	}
	const swaps = gpuiRemotePrefix + "swaps_there_and_back"
	client, log := filepath.Join(dir, "window"), filepath.Join(dir, "log")
	// A script stands in for the part of the launcher that opens a window.
	launcher := fmt.Sprintf(`#!/bin/sh
case "$1" in ""|--host=*) ;; *) exec %q "$@" ;; esac
export QROUTON_TRIP_HOST= QROUTON_TRIP_ENDPOINT=%q QROUTON_TRIP_READY="$0.ready.$$"
if [ -n "$1" ]; then QROUTON_TRIP_HOST="${1#--host=}" QROUTON_TRIP_ENDPOINT=%q; fi
%q --format pretty --nocapture --exact %s > "$0.log.$$" 2>&1 &
echo $! >> "$0.pids"
while [ ! -e "$QROUTON_TRIP_READY" ]; do kill -0 $! || exit 1; sleep 0.02; done
`, near.ports.bin, workbench.Discover().GRPC, link.Data, client, swaps)
	if err := errors.Join(os.Link(binary, client), os.WriteFile(filepath.Join(dir, appName), []byte(launcher), 0o700)); err != nil {
		t.Fatal(err)
	}
	t.Setenv("QROUTON_TRIP_LOG", log)
	t.Cleanup(func() {
		if !t.Failed() {
			return
		}
		logs, _ := filepath.Glob(filepath.Join(dir, appName+".log.*"))
		for _, name := range logs {
			said, _ := os.ReadFile(name)
			t.Logf("%s:\n%s", name, said)
		}
		pids, _ := os.ReadFile(filepath.Join(dir, appName+".pids"))
		for field := range strings.FieldsSeq(string(pids)) {
			if pid, _ := strconv.Atoi(field); pid > 1 {
				_ = syscall.Kill(pid, syscall.SIGKILL)
			}
		}
	})
	first, out := exec.CommandContext(ctx, client, "--format", "pretty", "--nocapture", "--exact", swaps), &lockedBuffer{}
	first.Env = append(os.Environ(), "QROUTON_TRIP_ENDPOINT="+workbench.Discover().GRPC)
	first.Stdout, first.Stderr = out, out
	if err := first.Run(); err != nil || !strings.Contains(out.String(), "test result: ok. 1 passed") {
		t.Fatalf("the first window: %v\n%s", err, out)
	}
	visited := func() string { body, _ := os.ReadFile(log); return string(body) }
	const journey = "here\nthere\nhere\nthere\n"
	eventually(t, "the last window", func() bool { return visited() == journey })
	near.nothingLeft(t)
	eventually(t, "every window to pass", func() bool {
		passed := 0
		logs, _ := filepath.Glob(filepath.Join(dir, appName+".log.*"))
		for _, name := range logs {
			if said, _ := os.ReadFile(name); strings.Contains(string(said), "test result: ok. 1 passed") {
				passed++
			}
		}
		return passed == 3
	})
	if near.pid(t) != nearPid || forge.pid(t) != farPid {
		t.Error("a swap replaced a daemon")
	}
}

func gpuiSetup(t *testing.T) string {
	t.Helper()
	socket := fixtureSocket(t)
	cfg := &config.Config{Root: filepath.Dir(socket), Orgs: []string{"fixture"}, Profiles: map[string][]config.RunnerProfile{"codex": {{ID: "offline", Label: "Offline", Dir: t.TempDir()}}}}
	if err := config.Save(cfg); err != nil {
		t.Fatal(err)
	}
	var repos []github.Repo
	for _, name := range []string{"api", "docs", "broken"} {
		path := filepath.Join(t.TempDir(), name+".git")
		if name != "broken" {
			gittest.Run(t, "", "clone", "--bare", gittest.Origin(t, name), path)
		}
		repos = append(repos, github.Repo{Org: "fixture", Name: name, DefaultBranch: "main", SSHURL: path})
	}
	if err := github.WriteRepoCache(cfg.Orgs, repos); err != nil {
		t.Fatal(err)
	}
	ports := fixturePorts{workbenchPorts{cfg: cfg}}
	server, err := api.Start(core.Options{Root: cfg.Root, Config: cfg, Launcher: ports}, socket, "fixture")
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

// gpuiCleanup serves a session whose repository is a real worktree of a mirror.
func gpuiCleanup(t *testing.T) string {
	t.Helper()
	socket := fixtureSocket(t)
	cfg := &config.Config{Root: filepath.Dir(socket), Welcomed: true, ThoughtsPlacementChecked: true}
	const branch = "fix/refund-retries"
	mirror := filepath.Join(cfg.Root, ".mirrors", "harbour", "api.git")
	gittest.Run(t, "", "clone", "--bare", gittest.Origin(t, "api"), mirror)
	for slug, repos := range map[string][]session.ManifestRepo{
		"harbour": {{Org: "harbour", Name: "api", Role: session.RepoRoleEditing, WorktreePath: "src/api", Branch: branch, DefaultBranch: "main"}},
		"orchard": nil,
	} {
		root := filepath.Join(cfg.Root, slug)
		if err := os.Mkdir(root, 0700); err != nil {
			t.Fatal(err)
		}
		if repos != nil {
			gittest.Run(t, mirror, "worktree", "add", "-b", branch, filepath.Join(sessionpaths.Src(root), "api"), "main")
		}
		if err := session.WriteManifest(root, session.Manifest{Name: slug, Slug: slug, Mode: session.ModeAssistant, Repos: repos}); err != nil {
			t.Fatal(err)
		}
	}
	server, err := api.Start(core.Options{Root: cfg.Root, Config: cfg, Launcher: fixturePorts{workbenchPorts{cfg: cfg}}}, socket, "fixture")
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

type settingsPorts struct{ fixturePorts }

func (p settingsPorts) Runners() ([]assembly.Runner, error) {
	return assembly.WithProfiles([]assembly.Runner{{ID: "codex", Label: "Codex", Installed: true}, {ID: "other", Label: "Other", Installed: true}}, p.cfg.Snapshot().Profiles), nil
}
func (p settingsPorts) ProbeSignIn(_ context.Context, _ string, profile config.RunnerProfile) launch.SignIn {
	if _, err := os.Stat(filepath.Join(p.cfg.Snapshot().Root, "login-"+profile.ID)); err == nil {
		return launch.SignIn{State: launch.SignInSignedIn, Email: "fixture@example.invalid"}
	}
	return launch.SignIn{State: launch.SignInSignedOut}
}
func (p settingsPorts) SignInCommand(_ string, profile config.RunnerProfile) ([]string, error) {
	script := `case "$1" in
 offline) exit 7;;
 wait) while [ ! -e "$2/resume" ]; do sleep .05; done;;
 esac
 touch "$2/login-$1"`
	return []string{"/bin/sh", "-c", script, "fixture", profile.ID, p.cfg.Snapshot().Root}, nil
}

func gpuiSettings(t *testing.T, more ...string) string {
	t.Helper()
	socket := fixtureSocket(t)
	cfg := &config.Config{Root: filepath.Dir(socket), Welcomed: true, ThoughtsPlacementChecked: true, Profiles: map[string][]config.RunnerProfile{"codex": {{ID: "offline", Label: "Offline", Dir: t.TempDir()}}}}
	if err := config.Save(cfg); err != nil {
		t.Fatal(err)
	}
	for _, slug := range append([]string{"harbour", "orchard"}, more...) {
		root := filepath.Join(cfg.Root, slug)
		if err := os.Mkdir(root, 0700); err != nil {
			t.Fatal(err)
		}
		if err := session.WriteManifest(root, session.Manifest{Name: slug, Slug: slug, Mode: session.ModeAssistant}); err != nil {
			t.Fatal(err)
		}
	}
	ports := settingsPorts{fixturePorts{workbenchPorts{cfg: cfg}}}
	server, err := api.Start(core.Options{Root: cfg.Root, Config: cfg, Launcher: ports}, socket, "fixture")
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
