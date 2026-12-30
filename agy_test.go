package main

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
)

const fakeAgyEnvVar = "QROUTON_FAKE_AGY"

// TestFakeAgy stands in for agy. It runs the hooks in the root it is given, one
// per payload it finds, and draws a spinner as it waits.
func TestFakeAgy(t *testing.T) {
	records := os.Getenv(fakeAgyEnvVar)
	if records == "" {
		t.Skip("only runs as a session's agent")
	}
	args := os.Args[slices.Index(os.Args, "--")+1:]
	root := args[slices.Index(args, "--gemini_dir")+1]
	for n := 0; ; n++ {
		payload, err := os.ReadFile(filepath.Join(records, fmt.Sprintf("%d.json", n)))
		for ; err != nil; payload, err = os.ReadFile(filepath.Join(records, fmt.Sprintf("%d.json", n))) {
			fmt.Print("\r.")
			time.Sleep(50 * time.Millisecond)
		}
		var event struct{ HookEventName string }
		if err := json.Unmarshal(payload, &event); err != nil {
			t.Fatal(err)
		}
		answer := runAgyHooks(t, root, event.HookEventName, payload)
		if err := os.WriteFile(filepath.Join(records, fmt.Sprintf("%d.answer", n)), []byte(answer), 0o644); err != nil {
			t.Fatal(err)
		}
	}
}

func runAgyHooks(t *testing.T, root, hook string, payload []byte) string {
	t.Helper()
	raw, err := os.ReadFile(filepath.Join(root, "config", "hooks.json"))
	if err != nil {
		t.Fatal(err)
	}
	type handler struct{ Command string }
	var hooks map[string]map[string][]struct {
		handler
		Hooks []handler
	}
	if err := json.Unmarshal(raw, &hooks); err != nil {
		t.Fatal(err)
	}
	var answers strings.Builder
	for _, definition := range hooks {
		for _, group := range definition[hook] {
			for _, run := range append(group.Hooks, group.handler) {
				if run.Command == "" {
					continue
				}
				cmd := exec.Command("sh", "-c", run.Command)
				cmd.Env, cmd.Stdin = append(os.Environ(), runMainEnvVar+"=1"), strings.NewReader(string(payload))
				out, err := cmd.Output()
				if err != nil {
					t.Fatalf("%s: %v", hook, err)
				}
				answers.Write(out)
			}
		}
	}
	return answers.String()
}

// Catches hooks that are written and never reach the daemon, and ones that
// refuse a tool once it has gone.
func TestAgyEndToEnd(t *testing.T) {
	in := newInstall(t)
	payloads := t.TempDir()
	bin, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	fake := filepath.Join(t.TempDir(), "agy")
	script := fmt.Sprintf("#!/bin/sh\nexec env -u %s %s='%s' '%s' '-test.run=^TestFakeAgy$' -- \"$@\"\n", runMainEnvVar, fakeAgyEnvVar, payloads, bin)
	if err := os.WriteFile(fake, []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	in.save(t, &config.Config{Root: in.root, Welcomed: true, Launch: map[string][]string{"agy": {fake}}})
	dir := filepath.Join(in.root, "otter")
	if err := os.Mkdir(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := session.WriteManifest(dir, session.Manifest{Slug: "otter", Mode: session.ModeAssistant, Runner: "agy"}); err != nil {
		t.Fatal(err)
	}
	socket := in.start(t)
	conn := in.window(t, socket)
	in.runSession(t, conn, "otter")

	summary := func() *qroutonv1.AgentSummary {
		snapshot, err := qroutonv1.NewEventServiceClient(conn).Snapshot(t.Context(), &qroutonv1.EventServiceSnapshotRequest{})
		if err != nil {
			t.Fatal(err)
		}
		for _, row := range snapshot.GetChrome().GetSessions() {
			if row.GetSlug() == "otter" {
				return row.GetSummary()
			}
		}
		return nil
	}
	question := `"toolCall":{"id":"1","name":"ask_question","args":{"questions":[{"question":"Red or blue?"}]}}`
	for n, step := range []struct{ hook, more, state, answer string }{
		{"PreInvocation", `"invocationNum":0`, "working", "{}"},
		{"PreToolUse", question, "needs_you", `{"decision":"allow"}`},
		{"PostToolUse", question, "working", "{}"},
		{"Stop", `"fullyIdle":true`, "your_turn", `{"decision":"allow"}`},
	} {
		payload := fmt.Sprintf(`{"hookEventName":%q,"conversationId":"a","rootConversationId":"a",%s}`, step.hook, step.more)
		name := filepath.Join(payloads, fmt.Sprint(n))
		if err := os.WriteFile(name+".part", []byte(payload), 0o644); err != nil {
			t.Fatal(err)
		}
		if err := os.Rename(name+".part", name+".json"); err != nil {
			t.Fatal(err)
		}
		eventually(t, step.hook+" to read "+step.state, func() bool {
			s := summary()
			return s.GetTools() && s.GetState() == step.state
		})
		eventually(t, "the answer to "+step.hook, func() bool {
			got, _ := os.ReadFile(name + ".answer")
			return strings.TrimSpace(string(got)) == step.answer
		})
	}

	in.signal(t, syscall.SIGTERM)
	eventually(t, "the daemon to stop", func() bool { return !workbench.Answered(socket) })
	call := []byte(`{"hookEventName":"PreToolUse","conversationId":"a","rootConversationId":"a","toolCall":{"id":"2","name":"run_command"}}`)
	if got := runAgyHooks(t, filepath.Join(dir, ".qrouton", "agy"), "PreToolUse", call); strings.TrimSpace(got) != `{"decision":"allow"}` {
		t.Fatalf("with no daemon the hook answered %q", got)
	}
}
