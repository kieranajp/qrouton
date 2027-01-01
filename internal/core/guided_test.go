package core

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/agentevent"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/gittest"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// guidedBench is a session in the background with an agent at its prompt, and
// every line qrouton types recorded with the terminal it went to.
type guidedBench struct {
	t       *testing.T
	kernel  *Core
	picker  *Picker
	state   *SessionState
	root    string
	refuse  error
	stall   error
	mu      sync.Mutex
	lines   []string
	went    []string
	replace int
}

func openGuided(t *testing.T, provider string) *guidedBench {
	t.Helper()
	kernel, _, root := pickerCore(t)
	b := &guidedBench{t: t, kernel: kernel, root: root, state: kernel.Sessions.BySlug("background")}
	cfg := &config.Config{Root: filepath.Dir(root)}
	repo := github.Repo{Org: "org", Name: "svc", SSHURL: gittest.Origin(t, "svc"), DefaultBranch: "main"}
	b.picker = newPicker(t.Context(), cfg, kernel.Sessions,
		&Repositories{cfg: cfg, errs: map[string]error{}, repos: []github.Repo{repo}},
		emitFunc(func(string, any) {}), func(string) { b.mu.Lock(); b.replace++; b.mu.Unlock() })
	b.picker.summary = summaryWait{poll: 5 * time.Millisecond, quiet: 60 * time.Millisecond, limit: waitCeiling}
	t.Cleanup(b.picker.stop)
	b.state.agents.begin(provider, 1)
	return b
}

// send stands in for the terminal: refuse is a grant that no longer holds, and
// stall a write that never reported back.
func (b *guidedBench) send(terminal string, data []byte, before func() error) error {
	if b.refuse != nil {
		return b.refuse
	}
	if err := before(); err != nil {
		return err
	}
	b.mu.Lock()
	defer b.mu.Unlock()
	b.lines, b.went = append(b.lines, string(data)), append(b.went, terminal)
	return b.stall
}

func (b *guidedBench) sent() int {
	b.mu.Lock()
	defer b.mu.Unlock()
	return len(b.lines)
}

func (b *guidedBench) replaced() int {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.replace
}

func (b *guidedBench) ask(in *qroutonv1.PickerInput) error {
	return b.picker.SwitchToGuided("background", in, b.send)
}

func (b *guidedBench) mustAsk(in *qroutonv1.PickerInput) {
	b.t.Helper()
	if err := b.ask(in); err != nil {
		b.t.Fatal(err)
	}
}

func (b *guidedBench) hook(event workbench.AgentEventRequest) {
	event.Provider, event.Generation, event.Timestamp = b.state.agents.provider, 1, time.Now()
	b.state.agents.apply(event)
}

func (b *guidedBench) write(summary string, at time.Time) {
	b.t.Helper()
	path := sessionpaths.Handoff(b.root)
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		b.t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(summary), 0o600); err != nil {
		b.t.Fatal(err)
	}
	if at.IsZero() {
		// A file's own stamp can be a clock tick behind, and these tests write that soon.
		at = time.Now()
	}
	if err := os.Chtimes(path, at, at); err != nil {
		b.t.Fatal(err)
	}
}

func (b *guidedBench) manifest() session.Manifest {
	b.t.Helper()
	m, err := session.Load(b.root)
	if err != nil {
		b.t.Fatal(err)
	}
	return m
}

func (b *guidedBench) shown() status.GuidedSwitch { return b.state.switchShown() }

// stays fails if the session switches while several checks go by.
func (b *guidedBench) stays(why string) {
	b.t.Helper()
	time.Sleep(30 * b.picker.summary.poll)
	if got := b.shown().Phase; got != status.SwitchWriting || b.manifest().EffectiveMode() != session.ModeAssistant {
		b.t.Fatalf("%s: phase %q, mode %q", why, got, b.manifest().EffectiveMode())
	}
}

func (b *guidedBench) switches(why string) {
	b.t.Helper()
	waitFor(b.t, why, func() bool { return b.replaced() == 1 })
	waitFor(b.t, "the switch to leave the header", func() bool { return b.shown().Phase == "" })
	if m := b.manifest(); m.EffectiveMode() != session.ModeRPI {
		b.t.Fatalf("%s: mode %q", why, m.EffectiveMode())
	}
}

const (
	working    = agentevent.HookUserPromptSubmit
	turnEnded  = agentevent.HookStop
	permission = agentevent.HookNotification
)

// Catches a line typed over a working agent, into its question, or for picks that can't be used.
func TestGuidedLineIsNotSentWhenTheAgentOrThePicksCannotTakeIt(t *testing.T) {
	noGrant := errors.New("no control")
	for name, tc := range map[string]struct {
		provider string
		before   func(*guidedBench)
		in       *qroutonv1.PickerInput
		want     error
	}{
		"working": {before: func(b *guidedBench) {
			b.hook(workbench.AgentEventRequest{Hook: working})
		}, want: ErrAgentWorking},
		"waiting for helpers": {before: func(b *guidedBench) {
			b.hook(workbench.AgentEventRequest{Hook: working})
			b.hook(workbench.AgentEventRequest{Hook: agentevent.HookSubagentStart, AgentID: "a", AgentType: "x"})
			b.hook(workbench.AgentEventRequest{Hook: turnEnded})
		}, want: ErrAgentDelegating},
		"needs you": {before: func(b *guidedBench) {
			b.hook(workbench.AgentEventRequest{Hook: permission, NotificationType: notificationPermission})
		}, want: ErrAgentNeedsYou},
		"stopped": {before: func(b *guidedBench) {
			b.state.agents.exitWithProvider(agentProviderClaude, 0)
		}, want: ErrAgentStopped},
		"codex drawing": {provider: agentProviderCodex, before: func(b *guidedBench) {
			b.state.agents.output()
		}, want: ErrAgentWorking},
		"codex waiting for helpers": {provider: agentProviderCodex, before: func(b *guidedBench) {
			b.state.agents.lifecycle(workbench.DelegatedLifecycleRequest{Provider: agentProviderCodex, Generation: 1,
				Kind: workbench.LifecycleStart, ID: "a"})
		}, want: ErrAgentDelegating},
		"out of date grant": {before: func(b *guidedBench) { b.refuse = noGrant }, want: noGrant},
		"unknown repository": {in: &qroutonv1.PickerInput{Repos: []*qroutonv1.RepoPick{
			{Id: "org/svc", Role: "editing"}, {Id: "org/gone", Role: "reference"}}}, want: ErrPicksChanged},
		"unknown upgrade": {in: &qroutonv1.PickerInput{Upgrades: []string{"org/gone"}}, want: ErrPicksChanged},
		"nothing to edit": {in: &qroutonv1.PickerInput{Repos: []*qroutonv1.RepoPick{{Id: "org/svc", Role: "reference"}}}, want: ErrDraftRefused},
		"agent already asked": {before: func(b *guidedBench) {
			queueEscalation(b.t, b.kernel.Sessions, b.root)
		}, want: ErrSwitchAsked},
	} {
		t.Run(name, func(t *testing.T) {
			if tc.provider == "" {
				tc.provider = agentProviderClaude
			}
			b := openGuided(t, tc.provider)
			if tc.before != nil {
				tc.before(b)
			}
			if err := b.ask(tc.in); !errors.Is(err, tc.want) {
				t.Fatalf("confirm = %v, want %v", err, tc.want)
			}
			if b.sent() != 0 || b.shown().Phase != "" {
				t.Fatalf("sent %q, phase %q", b.lines, b.shown().Phase)
			}
			b.refuse = nil
			if _, done, err := b.picker.begin(t.Context(), b.root, ErrAddRunning); err != nil {
				t.Fatalf("a refusal left the session busy: %v", err)
			} else {
				done()
			}
		})
	}
}

// Catches the agent starting work, or asking something, while the line waits its turn to be typed.
func TestGuidedLineChecksTheAgentWhenItsTurnComes(t *testing.T) {
	b := openGuided(t, agentProviderClaude)
	err := b.picker.SwitchToGuided("background", nil, func(id string, data []byte, before func() error) error {
		b.hook(workbench.AgentEventRequest{Hook: permission, NotificationType: notificationPermission})
		return b.send(id, data, before)
	})
	if !errors.Is(err, ErrAgentNeedsYou) || b.sent() != 0 {
		t.Fatalf("confirm = %v, sent %q", err, b.lines)
	}
}

// Catches a double press, or a second window, asking the agent twice.
func TestTwoGuidedConfirmsSendOneLine(t *testing.T) {
	b := openGuided(t, agentProviderClaude)
	errs := make(chan error, 2)
	for range 2 {
		go func() { errs <- b.ask(nil) }()
	}
	first, second := <-errs, <-errs
	if (first == nil) == (second == nil) || !errors.Is(errors.Join(first, second), ErrSwitching) {
		t.Fatalf("confirms = %v, %v", first, second)
	}
	if b.sent() != 1 {
		t.Fatalf("sent %q", b.lines)
	}
	if err := b.picker.Confirm(t.Context(), "background", "", pickSvc); !errors.Is(err, ErrSwitching) {
		t.Fatalf("an add while the agent writes = %v", err)
	}
}

// Catches the line following the screen instead of the session that was confirmed.
func TestGuidedLineGoesToTheConfirmedSession(t *testing.T) {
	b := openGuided(t, agentProviderClaude)
	if b.kernel.Sessions.Current() == b.state {
		t.Fatal("the confirmed session is on screen")
	}
	b.mustAsk(nil)
	if b.went[0] != b.state.terminal || b.lines[0] != pasteStart+summaryRequest+pasteEnd+conversationSubmit {
		t.Fatalf("sent %q to %q", b.lines, b.went)
	}
	if strings.ContainsAny(summaryRequest, "\r\n\x1b") {
		t.Fatal("the line would be submitted early")
	}
}

// Catches a lost reply leading to the line being typed again, or to silence.
func TestAnUncertainGuidedLineIsReportedAndNotRepeated(t *testing.T) {
	b := openGuided(t, agentProviderClaude)
	b.stall = errors.New("write timed out")
	if err := b.ask(nil); !errors.Is(err, ErrLineUncertain) {
		t.Fatalf("confirm = %v", err)
	}
	time.Sleep(10 * b.picker.summary.poll)
	if b.sent() != 1 || b.shown().Phase != "" {
		t.Fatalf("sent %d, phase %q", b.sent(), b.shown().Phase)
	}
}

// Catches replacing the agent on notes from before the request, or before it finishes writing.
func TestGuidedSwitchWaitsForAFreshSummaryAndTheEndOfTheTurn(t *testing.T) {
	b := openGuided(t, agentProviderClaude)
	b.write("old notes", time.Time{})
	b.mustAsk(nil)
	b.hook(workbench.AgentEventRequest{Hook: working})
	b.hook(workbench.AgentEventRequest{Hook: turnEnded})
	b.stays("a turn that left the summary from before the request")
	b.hook(workbench.AgentEventRequest{Hook: working})
	b.write(" \n", time.Time{})
	b.stays("an empty summary")
	b.write("half of", time.Time{})
	b.stays("a summary while the agent still works")
	b.hook(workbench.AgentEventRequest{Hook: permission, NotificationType: notificationPermission})
	b.stays("the agent asking something")
	b.write("half of it, then the rest", time.Time{})
	b.hook(workbench.AgentEventRequest{Hook: turnEnded})
	b.switches("a finished summary")
	if b.sent() != 1 {
		t.Fatalf("sent %q", b.lines)
	}
}

// Catches a turn that ended without a summary counting once somebody touches the file.
func TestGuidedSwitchIgnoresATurnThatEndedWithNoSummary(t *testing.T) {
	b := openGuided(t, agentProviderClaude)
	b.mustAsk(nil)
	b.hook(workbench.AgentEventRequest{Hook: working})
	b.hook(workbench.AgentEventRequest{Hook: turnEnded})
	b.stays("no summary")
	b.hook(workbench.AgentEventRequest{Hook: working})
	b.write("at last", time.Time{})
	b.stays("the next turn still running")
	b.hook(workbench.AgentEventRequest{Hook: turnEnded})
	b.switches("the next turn ending")
}

// Catches the agent's last turn, over before the request, counting as the end of this one.
func TestGuidedSwitchIgnoresTheTurnBeforeTheRequest(t *testing.T) {
	b := openGuided(t, agentProviderClaude)
	b.hook(workbench.AgentEventRequest{Hook: working})
	b.hook(workbench.AgentEventRequest{Hook: turnEnded})
	b.mustAsk(nil)
	b.write("half of", time.Time{})
	b.stays("a summary begun before the new turn was reported")
}

// Catches switching on a partial file from an agent that never says its turn is over.
func TestGuidedSwitchWaitsForAStillFileFromAnAgentThatReportsNoTurns(t *testing.T) {
	b := openGuided(t, agentProviderCodex)
	b.mustAsk(nil)
	began := time.Now()
	for text := "a"; time.Since(began) < 4*b.picker.summary.quiet; text += "a" {
		b.write(text, time.Time{})
		if b.shown().Phase != status.SwitchWriting {
			t.Fatal("switched while the summary was still growing")
		}
		time.Sleep(b.picker.summary.poll)
	}
	b.switches("a summary left alone")
}

// Catches repositories picked in the dialog being dropped by the time the agent has written.
func TestGuidedSwitchAddsTheRepositoriesPickedWhenItWasConfirmed(t *testing.T) {
	b := openGuided(t, agentProviderClaude)
	b.mustAsk(pickSvc)
	b.picker.repos.mu.Lock()
	b.picker.repos.repos = nil
	b.picker.repos.mu.Unlock()
	if err := session.UpdateManifest(b.root, func(m session.Manifest) (session.Manifest, error) {
		m.Name = "Renamed meanwhile"
		return m, nil
	}); err != nil {
		t.Fatal(err)
	}
	b.hook(workbench.AgentEventRequest{Hook: working})
	b.write("continue here", time.Time{})
	b.hook(workbench.AgentEventRequest{Hook: turnEnded})
	b.switches("a finished summary")
	if m := b.manifest(); len(m.Repos) != 1 || m.Repos[0].Name != "svc" || m.Name != "Renamed meanwhile" {
		t.Fatalf("switched session = %+v", m)
	}
}

// Catches a wait that ends without switching but still changes the session, or never ends.
func TestAGuidedWaitThatEndsLeavesTheSessionAlone(t *testing.T) {
	for name, tc := range map[string]struct {
		end   func(*guidedBench)
		phase string
		why   error
	}{
		"cancel": {end: func(b *guidedBench) {
			if err := b.picker.CancelSwitch("background"); err != nil {
				b.t.Fatal(err)
			}
			if b.shown().Phase != "" {
				b.t.Fatalf("phase after Cancel = %q", b.shown().Phase)
			}
		}},
		"stopped": {end: func(b *guidedBench) { b.state.agents.exitWithProvider(agentProviderClaude, 1) },
			phase: status.SwitchFailed, why: ErrSwitchAgentStopped},
		"restarted": {end: func(b *guidedBench) { b.state.agents.begin(agentProviderClaude, 2) },
			phase: status.SwitchFailed, why: ErrSwitchAgentStopped},
		"time limit": {end: func(b *guidedBench) {}, phase: status.SwitchFailed, why: ErrSwitchTimeout},
	} {
		t.Run(name, func(t *testing.T) {
			b := openGuided(t, agentProviderClaude)
			if name == "time limit" {
				b.picker.summary.limit = 40 * time.Millisecond
			}
			before, err := os.ReadFile(sessionpaths.Manifest(b.root))
			if err != nil {
				t.Fatal(err)
			}
			b.mustAsk(nil)
			tc.end(b)
			waitFor(t, "the wait to end", func() bool { return b.shown().Phase == tc.phase })
			if tc.why != nil && b.shown().Error != tc.why.Error() {
				t.Fatalf("reason = %q", b.shown().Error)
			}
			b.write("too late", time.Time{})
			b.hook(workbench.AgentEventRequest{Hook: turnEnded})
			time.Sleep(20 * b.picker.summary.poll)
			after, err := os.ReadFile(sessionpaths.Manifest(b.root))
			if err != nil {
				t.Fatal(err)
			}
			if string(before) != string(after) || b.replaced() != 0 {
				t.Fatalf("manifest = %s", after)
			}
		})
	}
}

// Catches Cancel being accepted once the switch has begun, or losing to a summary it beat.
func TestCancelRacingTheGuidedSwitchHasOneWinner(t *testing.T) {
	for range 20 {
		b := openGuided(t, agentProviderClaude)
		b.picker.summary.poll = time.Millisecond
		b.mustAsk(nil)
		b.hook(workbench.AgentEventRequest{Hook: working})
		b.write("done", time.Time{})
		b.hook(workbench.AgentEventRequest{Hook: turnEnded})
		err := b.picker.CancelSwitch("background")
		b.picker.running.Wait()
		cancelled := err == nil && b.manifest().EffectiveMode() == session.ModeAssistant && b.replaced() == 0
		switched := b.manifest().EffectiveMode() == session.ModeRPI && b.replaced() == 1
		if cancelled == switched || (switched && err != nil && !errors.Is(err, ErrSwitchStarted)) {
			t.Fatalf("cancel = %v, mode %q, replaced %d", err, b.manifest().EffectiveMode(), b.replaced())
		}
	}
}

// Catches a summary found just before Cancel starting the switch just after it.
func TestACancelledGuidedSwitchCannotBegin(t *testing.T) {
	b := openGuided(t, agentProviderClaude)
	b.mustAsk(nil)
	b.state.mu.Lock()
	g := b.state.guided
	b.state.mu.Unlock()
	if err := b.picker.CancelSwitch("background"); err != nil {
		t.Fatal(err)
	}
	if b.state.advance(g, status.SwitchWriting, status.SwitchSwitching) {
		t.Fatal("the switch began after Cancel")
	}
}

// Catches an agent that calls escalate anyway opening a second dialog, or hanging after Cancel.
func TestAnEscalateDuringTheGuidedWaitJoinsIt(t *testing.T) {
	escalate := func(b *guidedBench) {
		if err := b.kernel.Sessions.QueuePicker(workbench.PickerRequest{SessionRoot: b.root, Deadline: time.Now().Add(time.Minute)}); err != nil {
			b.t.Fatal(err)
		}
		if b.state.PendingPicker() != nil {
			b.t.Fatal("escalate opened a second request")
		}
	}
	t.Run("cancel", func(t *testing.T) {
		b := openGuided(t, agentProviderClaude)
		b.mustAsk(nil)
		b.hook(workbench.AgentEventRequest{Hook: working})
		asked := time.Now()
		escalate(b)
		b.stays("escalate with no summary")
		if err := b.picker.CancelSwitch("background"); err != nil {
			t.Fatal(err)
		}
		got := b.manifest().Escalation
		if got == nil || got.Status != session.EscalationCancelled || !got.At.After(asked) {
			t.Fatalf("escalate was not answered: %+v", got)
		}
	})
	t.Run("ready", func(t *testing.T) {
		b := openGuided(t, agentProviderClaude)
		b.mustAsk(nil)
		b.hook(workbench.AgentEventRequest{Hook: working})
		b.write("continue here", time.Time{})
		b.stays("a summary mid-turn")
		escalate(b)
		b.switches("escalate after the summary")
		if got := b.manifest().Escalation; got == nil || got.Status != session.EscalationConfirmed {
			t.Fatalf("outcome = %+v", got)
		}
	})
}

// Catches a half-written summary replacing the agent because the user pressed
// Escape, with or without an escalate call that Escape also ended.
func TestAnInterruptedTurnDoesNotFinishTheSummary(t *testing.T) {
	for _, escalated := range []bool{false, true} {
		b := openGuided(t, agentProviderClaude)
		b.mustAsk(nil)
		b.hook(workbench.AgentEventRequest{Hook: working})
		if escalated {
			if err := b.kernel.Sessions.QueuePicker(workbench.PickerRequest{SessionRoot: b.root, Deadline: time.Now().Add(time.Minute)}); err != nil {
				t.Fatal(err)
			}
		}
		b.hook(workbench.AgentEventRequest{Hook: agentevent.HookPostToolUseFailure, Tool: "Bash", ToolUseID: "one", Interrupt: true})
		b.write("half of", time.Time{})
		b.stays("an interrupted turn")
		b.hook(workbench.AgentEventRequest{Hook: working})
		b.stays("the turn after it")
		b.write("all of it", time.Time{})
		b.hook(workbench.AgentEventRequest{Hook: turnEnded})
		b.switches("a turn that ended by itself")
	}
}

// Catches the agent being replaced in the middle of work it was given during the clone.
func TestAGuidedSwitchDoesNotReplaceAnAgentThatIsWorkingAgain(t *testing.T) {
	b := openGuided(t, agentProviderClaude)
	var once sync.Once
	b.picker.events = emitFunc(func(event string, _ any) {
		if event == assemblyProgressName {
			once.Do(func() { b.hook(workbench.AgentEventRequest{Hook: working}) })
		}
	})
	b.mustAsk(pickSvc)
	b.hook(workbench.AgentEventRequest{Hook: working})
	b.write("continue here", time.Time{})
	b.hook(workbench.AgentEventRequest{Hook: turnEnded})
	waitFor(t, "the switch to stop", func() bool { return b.shown().Phase == status.SwitchFailed })
	if m := b.manifest(); b.shown().Error != ErrAgentWorking.Error() || m.EffectiveMode() != session.ModeAssistant || len(m.Repos) != 1 || b.replaced() != 0 {
		t.Fatalf("%+v left %+v", b.shown(), m)
	}
}

// Catches Cancel claiming to stop a switch that goes on to replace the agent.
func TestCancelIsRefusedOnceTheGuidedSwitchHasBegun(t *testing.T) {
	b := openGuided(t, agentProviderClaude)
	var once sync.Once
	cancelled := make(chan error, 1)
	b.picker.events = emitFunc(func(event string, _ any) {
		if event == assemblyProgressName {
			once.Do(func() { cancelled <- b.picker.CancelSwitch("background") })
		}
	})
	b.mustAsk(pickSvc)
	b.hook(workbench.AgentEventRequest{Hook: working})
	b.write("continue here", time.Time{})
	b.hook(workbench.AgentEventRequest{Hook: turnEnded})
	b.switches("a finished summary")
	if err := <-cancelled; !errors.Is(err, ErrSwitchStarted) {
		t.Fatalf("cancel during the switch = %v", err)
	}
}

// Catches a failed clone hiding its reason, losing what finished, or blocking another try.
func TestAGuidedSwitchThatCannotCloneSaysWhyAndCanBeTriedAgain(t *testing.T) {
	b := openGuided(t, agentProviderClaude)
	bad := github.Repo{Org: "org", Name: "bad", SSHURL: filepath.Join(t.TempDir(), "missing"), DefaultBranch: "main"}
	b.picker.repos.repos = append(b.picker.repos.repos, bad)
	b.mustAsk(&qroutonv1.PickerInput{Repos: []*qroutonv1.RepoPick{
		{Id: "org/svc", Role: "editing"}, {Id: "org/bad", Role: "reference"}}})
	b.hook(workbench.AgentEventRequest{Hook: working})
	b.write("continue here", time.Time{})
	b.hook(workbench.AgentEventRequest{Hook: turnEnded})
	waitFor(t, "the failure", func() bool { return b.shown().Phase == status.SwitchFailed })
	if m := b.manifest(); b.shown().Error == "" || m.EffectiveMode() != session.ModeAssistant || len(m.Repos) != 1 || b.replaced() != 0 {
		t.Fatalf("failure %+v left %+v", b.shown(), m)
	}
	b.mustAsk(nil)
	if b.shown().Phase != status.SwitchWriting || b.sent() != 2 {
		t.Fatalf("trying again: %+v, sent %d", b.shown(), b.sent())
	}
}
