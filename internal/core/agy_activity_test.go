package core

import (
	"bufio"
	"bytes"
	"encoding/json"
	"os"
	"strings"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/agentevent"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
)

type agyRun struct {
	t      *testing.T
	clock  *activityClock
	state  *SessionState
	client *fakeClient
	notify func(changed, alert bool)
}

func newAgyRun(t *testing.T) *agyRun {
	t.Helper()
	r := &agyRun{t: t, clock: &activityClock{at: time.Now()}, client: newFakeClient()}
	reg := newSessionsWithActivity(r.clock.now)
	r.state = reg.add(sessionDir(t, t.TempDir(), "octopus"), []string{"/bin/cat"}, os.Environ())
	r.state.agents.begin(agentProviderAgy, 1)
	r.notify = attend(r.state, func() *SessionState { return nil }, func() {}, ringer(&config.Config{}, r.client, r.state, unwatched))
	return r
}

// send applies an event a second after the last, with the terminal still drawing.
func (r *agyRun) send(hook string, fill func(*workbench.AgentEventRequest)) {
	r.clock.at = r.clock.at.Add(time.Second)
	r.state.agents.output()
	event := workbench.AgentEventRequest{Provider: agentProviderAgy, Generation: 1, Hook: hook, Timestamp: r.clock.at}
	if fill != nil {
		fill(&event)
	}
	r.notify(r.state.agents.apply(event))
}

func (r *agyRun) is(step, state string, rung int, unread bool) {
	r.t.Helper()
	snapshot := r.state.agents.snapshot()
	if got := agentSummary(snapshot); got.State != state || len(r.client.rung) != rung || snapshot.Unread != unread {
		r.t.Fatalf("%s: %s, chimed %d, unread %v; want %s, %d, %v", step, got.State, len(r.client.rung), snapshot.Unread, state, rung, unread)
	}
}

func (r *agyRun) silence() { r.clock.at = r.clock.at.Add(activityQuiet) }

func inSubagent(e *workbench.AgentEventRequest) { e.AgentID, e.AgentType = "sub-1", "subagent" }

func fullyIdle(e *workbench.AgentEventRequest) { e.FullyIdle = true }

func calling(id, tool, target string) func(*workbench.AgentEventRequest) {
	return func(e *workbench.AgentEventRequest) { e.ToolUseID, e.Tool, e.Target = id, tool, target }
}

// Catches a turn that ends without a chime or with two, and one that chimes or
// hands over while a subagent still runs.
func TestAgyTurnRingsOnce(t *testing.T) {
	t.Parallel()
	r := newAgyRun(t)
	r.send(agentevent.HookUserPromptSubmit, nil)
	r.is("prompt", agentStateWorking, 0, false)
	r.send(agentevent.HookSubagentStart, inSubagent)
	r.is("working beside a subagent", agentStateWorking, 0, false)
	r.send(agentevent.HookStop, nil)
	r.is("stop over a live subagent", agentStateWaitingAgents, 0, false)
	r.silence()
	r.is("silence while waiting", agentStateWaitingAgents, 0, false)
	r.send(agentevent.HookUserPromptSubmit, nil)
	r.send(agentevent.HookSubagentStop, inSubagent)
	r.is("the subagent's stop", agentStateWorking, 0, false)
	r.send(agentevent.HookPreToolUse, calling("1", agentevent.ToolAskUserQuestion, "Red or blue?"))
	r.is("question", agentStateNeedsYou, 1, true)
	r.silence()
	r.is("silence over a question", agentStateNeedsYou, 1, true)
	r.state.agents.input()
	r.silence()
	r.is("moving through the answers", agentStateNeedsYou, 1, false)
	r.send(agentevent.HookPostToolUse, calling("1", agentevent.ToolAskUserQuestion, "Red or blue?"))
	r.is("answer", agentStateWorking, 1, false)
	r.send(agentevent.HookPreToolUse, calling("2", "Bash", "serve"))
	r.send(agentevent.HookUserPromptSubmit, nil)
	if tool := stateOf(t, r.state.agents, agentRootID).Tool; tool != "" {
		t.Fatalf("a background command is still shown as %s", tool)
	}
	r.send(agentevent.HookStop, nil)
	r.is("stop over a background command", agentStateYourTurn, 2, true)
	r.send(agentevent.HookPostToolUse, calling("2", "Bash", "serve"))
	r.send(agentevent.HookStop, fullyIdle)
	r.is("a second stop", agentStateYourTurn, 2, true)

	r.state.agents.input()
	r.send(agentevent.HookUserPromptSubmit, nil)
	r.send(agentevent.HookSubagentStart, inSubagent)
	r.send(agentevent.HookPreToolUse, func(e *workbench.AgentEventRequest) { calling("3", "Bash", "serve")(e); inSubagent(e) })
	r.send(agentevent.HookSubagentStart, inSubagent)
	if tool := stateOf(t, r.state.agents, "sub-1").Tool; tool != "" {
		t.Fatalf("the subagent's background command is still shown as %s", tool)
	}
	r.send(agentevent.HookStop, fullyIdle)
	r.is("stop after killing the subagent", agentStateYourTurn, 3, true)
	if sub := stateOf(t, r.state.agents, "sub-1"); sub.State != agentStateEnded {
		t.Fatalf("the killed subagent is %s", sub.State)
	}

	r.state.agents.input()
	r.send(agentevent.HookUserPromptSubmit, nil)
	r.send(agentevent.HookStopFailure, func(e *workbench.AgentEventRequest) { e.Message = "no quota" })
	r.is("error", agentStateNeedsYou, 4, true)
	if reason := stateOf(t, r.state.agents, agentRootID).Reason; reason != "no quota" {
		t.Fatalf("the error reads %q", reason)
	}
	r.state.agents.input()
	r.is("typing after an error", agentStateYourTurn, 4, false)
}

// Catches a session left waiting for ever on a subagent the main agent killed
// while a background command still runs.
func TestAgyKilledSubagentIsNotWaitedOn(t *testing.T) {
	t.Parallel()
	r := newAgyRun(t)
	r.send(agentevent.HookUserPromptSubmit, nil)
	r.send(agentevent.HookSubagentStart, inSubagent)
	r.send(agentevent.HookPostToolUse, func(e *workbench.AgentEventRequest) {
		calling("1", "manage_subagents", "")(e)
		e.Killed = []string{"sub-1"}
	})
	r.send(agentevent.HookStop, nil)
	r.is("stop", agentStateYourTurn, 1, true)
}

// Catches a session that says Working for ever after Escape, one that chimes
// for it, and one that goes back to Working as the user types.
func TestAgyEscapeEndsTheTurnQuietly(t *testing.T) {
	t.Parallel()
	r := newAgyRun(t)
	r.send(agentevent.HookUserPromptSubmit, nil)
	r.send(agentevent.HookPreToolUse, calling("1", "Bash", "sleep 25"))
	r.clock.at = r.clock.at.Add(activityQuiet - time.Millisecond)
	r.is("a pause", agentStateWorking, 0, false)
	r.clock.at = r.clock.at.Add(time.Millisecond)
	// Nothing reads the state before the terminal speaks again.
	r.state.agents.output()
	r.is("escape", agentStateYourTurn, 0, false)
	r.state.agents.input()
	r.is("typing", agentStateYourTurn, 0, false)
	if got := r.state.agents.state(); got != status.ActivityWaiting {
		t.Fatalf("the rail reads %s", got)
	}
	r.send(agentevent.HookUserPromptSubmit, nil)
	r.is("the next prompt", agentStateWorking, 0, false)
	r.silence()
	r.state.agents.input()
	r.is("silence", agentStateYourTurn, 0, false)
	r.send(agentevent.HookStop, fullyIdle)
	r.is("a stop after all", agentStateYourTurn, 1, true)

	r.clock.at = r.clock.at.Add(time.Minute)
	r.notify(r.state.agents.apply(workbench.AgentEventRequest{Provider: agentProviderAgy, Generation: 1,
		Hook: agentevent.HookUserPromptSubmit, Timestamp: r.clock.at}))
	r.is("waking before the terminal draws", agentStateWorking, 1, true)
}

// Catches a run that sends nothing claiming "Your turn" while it works.
func TestAgyWithoutEventsKeepsTerminalTiming(t *testing.T) {
	t.Parallel()
	r := newAgyRun(t)
	r.state.agents.output()
	r.is("output", agentStateWorking, 0, false)
	r.silence()
	r.is("silence", agentStateIdle, 0, false)
	if tree := agentTree(r.state.agents.snapshot(), "", ""); tree.Tools || !strings.Contains(tree.Coverage, "reports the root agent only") {
		t.Fatalf("tree = %+v", tree)
	}
	r.send(agentevent.HookUserPromptSubmit, nil)
	r.state.agents.begin(agentProviderAgy, 2)
	if caps := r.state.agents.snapshot().Capabilities; caps != (agentCapabilities{}) {
		t.Fatalf("a new run inherited %+v", caps)
	}
}

// Catches the desktop claiming to know which agent started another, or how one
// finished.
func TestAgyClaimsNoParentsOrOutcomes(t *testing.T) {
	t.Parallel()
	r := newAgyRun(t)
	r.send(agentevent.HookUserPromptSubmit, nil)
	r.send(agentevent.HookPreToolUse, calling("1", agentevent.ToolAgent, "Runner"))
	r.send(agentevent.HookSubagentStart, inSubagent)
	snapshot := r.state.agents.snapshot()
	if want := (agentCapabilities{Attention: true, Children: true, Tools: true}); snapshot.Capabilities != want {
		t.Fatalf("capabilities = %+v", snapshot.Capabilities)
	}
	tree := agentTree(snapshot, "", "")
	if !tree.Tools || !strings.Contains(tree.Coverage, "not permission requests or which agent started another") {
		t.Fatalf("tree = %+v", tree)
	}
	for _, node := range tree.Nodes {
		if !node.Root && node.Placed {
			t.Fatalf("the subagent is placed: %+v", node)
		}
	}
	if summary := agentSummary(snapshot); !summary.Tools || summary.Coverage != status.AgentCoverageFull || summary.Attention != status.AgentAttentionNone {
		t.Fatalf("summary = %+v", summary)
	}
}

// Catches a rule that holds for made-up events and not for the order and
// timing agy was recorded in.
func TestAgyRecordingReplays(t *testing.T) {
	t.Parallel()
	r := newAgyRun(t)
	start := r.clock.at
	want := map[float64]string{
		0.004: agentStateWorking, 5.847: agentStateWaitingAgents, 12.041: agentStateWaitingAgents, 14.545: agentStateWorking,
		15.036: agentStateNeedsYou, 25.337: agentStateWorking, 26.829: agentStateYourTurn, 30.879: agentStateWorking,
		49.589: agentStateWorking, 60.304: agentStateYourTurn, 80.138: agentStateYourTurn, 84.711: agentStateWorking, 85.878: agentStateYourTurn,
	}
	file, err := os.Open("../agentevent/testdata/agy-1.6.1/events.jsonl")
	if err != nil {
		t.Fatal(err)
	}
	defer file.Close()
	for scanner := bufio.NewScanner(file); scanner.Scan(); {
		var line struct {
			At    float64
			Input json.RawMessage
		}
		if err := json.Unmarshal(scanner.Bytes(), &line); err != nil {
			t.Fatal(err)
		}
		r.clock.at = start.Add(time.Duration(line.At * float64(time.Second)))
		r.state.agents.output()
		if event, err := agentevent.ReduceAgy(agentProviderAgy, "", bytes.NewReader(line.Input)); err == nil {
			event.Generation, event.Timestamp = 1, r.clock.at
			r.notify(r.state.agents.apply(event))
		}
		if state, ok := want[line.At]; ok {
			delete(want, line.At)
			if got := agentSummary(r.state.agents.snapshot()).State; got != state {
				t.Errorf("at %v the session is %s, want %s", line.At, got, state)
			}
		}
	}
	if len(want) != 0 {
		t.Errorf("the recording has nothing at %v", want)
	}
	// Nobody typed, so the question's chime is the only one.
	if len(r.client.rung) != 1 {
		t.Errorf("chimed %d times", len(r.client.rung))
	}
}
