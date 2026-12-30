package agentevent

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"os"
	"slices"
	"strings"
	"testing"

	"github.com/kieranajp/qrouton/internal/workbench"
)

// Catches a field or tool agy names differently from the recording, and a
// payload that cannot say which agent it is from being taken for the root's.
func TestAgyPayloadsReduce(t *testing.T) {
	file, err := os.Open("testdata/agy-1.6.1/events.jsonl")
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	var got, killed []string
	seen := map[string]workbench.AgentEventRequest{}
	scanner := bufio.NewScanner(file)
	for scanner.Scan() {
		var line struct{ Input json.RawMessage }
		if err := json.Unmarshal(scanner.Bytes(), &line); err != nil {
			t.Fatal(err)
		}
		event, err := ReduceAgy("agy", "/work", bytes.NewReader(line.Input))
		if errors.Is(err, errUnreportedHook) {
			continue
		}
		if err != nil {
			t.Fatal(err)
		}
		if (event.AgentID == "") != (event.AgentType == "") || event.ConversationID != "" || event.Provider != "agy" || event.Timestamp.IsZero() {
			t.Fatalf("event = %+v", event)
		}
		says := event.Hook
		if event.AgentID != "" {
			says = "sub:" + says
		}
		if event.Tool != "" {
			says += " " + event.Tool + " " + event.Target
			seen[event.Hook+" "+event.ToolUseID] = event
		}
		killed = append(killed, event.Killed...)
		if event.FullyIdle {
			says += " idle"
		}
		got = append(got, says)
	}
	if err := scanner.Err(); err != nil {
		t.Fatal(err)
	}
	want := []string{
		"UserPromptSubmit", "PreToolUse Bash cat note.txt", "PostToolUse Bash cat note.txt", "UserPromptSubmit",
		"PreToolUse Agent Shell Command Runner", "PostToolUse Agent Shell Command Runner", "UserPromptSubmit",
		"sub:SubagentStart", "Stop", "sub:PreToolUse Bash sleep 6; echo sub", "sub:PostToolUse Bash sleep 6; echo sub",
		"sub:SubagentStart", "sub:PreToolUse send_message ", "sub:PostToolUse send_message ", "sub:SubagentStart",
		"UserPromptSubmit", "sub:SubagentStop", "PreToolUse AskUserQuestion Choose red or blue.",
		"PostToolUse AskUserQuestion Choose red or blue.", "UserPromptSubmit", "Stop idle",
	}
	if len(got) < len(want) || !slices.Equal(got[:len(want)], want) {
		t.Fatalf("reduced to\n%s\nwant\n%s", strings.Join(got, "\n"), strings.Join(want, "\n"))
	}
	if want := []string{"00000000-0000-4000-8000-000000000003"}; !slices.Equal(killed, want) {
		t.Errorf("killed %v, want %v", killed, want)
	}
	for key := range seen {
		if id, ok := strings.CutPrefix(key, "PostToolUse "); ok && seen["PreToolUse "+id].Tool == "" {
			t.Errorf("no call opened %s", id)
		}
	}

	agent := `"conversationId":"a","rootConversationId":"a","cwd":"/work/src/api",`
	for input, want := range map[string]workbench.AgentEventRequest{
		`{` + agent + `"hookEventName":"PostToolUse","toolCall":{"id":"1","name":"edit_file","args":{"Path":"/work/a.go"}}}`:        {Hook: HookPostToolUse, Tool: "Edit", Target: "/work/a.go"},
		`{` + agent + `"hookEventName":"PostToolUse","error":"denied","toolCall":{"name":"read_file","args":{"Path":"/a"}}}`:        {Hook: HookPostToolUseFailure, Tool: "Read", Target: "/a", Message: "denied"},
		`{` + agent + `"hookEventName":"PreToolUse","toolCall":{"name":"search_web","args":{"query":"otters"}}}`:                    {Hook: HookPreToolUse, Tool: "WebSearch", Target: "otters"},
		`{` + agent + `"hookEventName":"PreToolUse","toolCall":{"name":"run_command","args":{"CommandLine":"cd /work/src && ls"}}}`: {Hook: HookPreToolUse, Tool: "Bash", Target: "ls"},
		`{` + agent + `"hookEventName":"PreToolUse","toolCall":{"name":"run_command"}}`:                                             {Hook: HookPreToolUse, Tool: "Bash"},
		`{` + agent + `"hookEventName":"Stop","terminationReason":"ERROR","error":"no quota"}`:                                      {Hook: HookStopFailure, Message: "no quota"},
		`{` + agent + `"hookEventName":"Stop","terminationReason":"ERROR"}`:                                                         {Hook: HookStopFailure, Message: agyErrorUnexplained},
	} {
		event, err := ReduceAgy("agy", "/work", strings.NewReader(input))
		if err != nil || event.Hook != want.Hook || event.Tool != want.Tool || event.Target != want.Target || event.Message != want.Message {
			t.Errorf("%s reduced to %+v, %v", input, event, err)
		}
	}
	if _, err := ReduceAgy("agy", "", strings.NewReader(`{"hookEventName":"Stop","conversationId":"a"}`)); err == nil {
		t.Error("a payload from before rootConversationId was reported")
	}
}
