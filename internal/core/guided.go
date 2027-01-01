package core

import (
	"context"
	"os"
	"sync/atomic"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/status"
)

// SendLine types data into a terminal and submits it. It calls before when the
// line's turn comes, and types nothing if that fails.
type SendLine func(terminal string, data []byte, before func() error) error

// summaryWait paces the wait for an agent's summary.
type summaryWait struct{ poll, quiet, limit time.Duration }

// guidedSwitch is one request to switch. The session's lock guards the first
// group. The rest is set before the line is typed.
type guidedSwitch struct {
	phase     string
	reason    string
	escalated bool
	// The agent's last escalate call holds its turn open between these.
	escalatedAt, escalateEnds time.Time

	generation uint64
	since      time.Time
	cancel     context.CancelFunc
	done       chan struct{}
}

// running holds from the confirm, before the line is typed, until the switch ends.
func (g *guidedSwitch) running() bool { return g != nil && g.phase != status.SwitchFailed }

func (s *SessionState) switchShown() status.GuidedSwitch {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.guided == nil {
		return status.GuidedSwitch{}
	}
	return status.GuidedSwitch{Phase: s.guided.phase, Error: s.guided.reason}
}

// advance moves a switch on, unless it was cancelled first.
func (s *SessionState) advance(g *guidedSwitch, from, to string) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.guided != g || g.phase != from {
		return false
	}
	g.phase = to
	return true
}

// SwitchToGuided asks the agent for a summary with one line, and returns once it
// is typed. The session switches when the summary is written, whoever is watching.
func (p *Picker) SwitchToGuided(slug string, in *qroutonv1.PickerInput, send SendLine) error {
	state, root, err := p.root(slug)
	if err != nil {
		return err
	}
	draft, err := p.guidedDraft(root, in)
	if err != nil {
		return err
	}
	ctx, release, err := p.begin(p.ctx, root, ErrSwitching)
	if err != nil {
		return err
	}
	ctx, cancel := context.WithCancel(ctx)
	g := &guidedSwitch{cancel: cancel, done: make(chan struct{})}
	if err := state.claim(g); err != nil {
		cancel()
		release()
		return err
	}
	if err := p.askForSummary(state, g, send); err != nil {
		p.endSwitch(state, root, g, false, nil, release)
		return err
	}
	state.advance(g, "", status.SwitchWriting)
	p.sessions.Touch()
	go func() {
		err := p.awaitSummary(ctx, slug, root, state, g)
		if err == nil {
			p.sessions.Touch()
			err = p.switchNow(ctx, slug, root, state, g, draft)
		}
		switched := err == nil
		if ctx.Err() != nil {
			err = nil
		}
		p.endSwitch(state, root, g, switched, err, release)
	}()
	return nil
}

// guidedDraft resolves the picks now, since the repository list may have changed
// by the time the agent has written.
func (p *Picker) guidedDraft(root string, in *qroutonv1.PickerInput) (assembly.Draft, error) {
	m, err := session.Load(root)
	if err != nil {
		return assembly.Draft{}, err
	}
	if m.EffectiveMode() != session.ModeAssistant {
		return assembly.Draft{}, ErrAlreadyGuided
	}
	draft := p.draft(m, nil, in)
	if len(draft.Repos) != len(in.GetRepos()) || len(draft.Upgrades) != len(in.GetUpgrades()) {
		return assembly.Draft{}, ErrPicksChanged
	}
	draft.AllowEmpty = len(draft.Repos) == 0
	if problems := assembly.CheckAdditions(m, draft); len(problems) > 0 {
		return assembly.Draft{}, draftRefused(problems[0])
	}
	return draft, nil
}

func (s *SessionState) claim(g *guidedSwitch) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.pendingPickerLocked() != nil {
		return ErrSwitchAsked
	}
	s.guided = g
	return nil
}

// askForSummary types the line only if the agent is at its prompt when the
// line's turn comes. Once typing has begun, a failure can't say what arrived.
func (p *Picker) askForSummary(state *SessionState, g *guidedSwitch, send SendLine) error {
	if !state.alive() {
		return ErrAgentStopped
	}
	const waiting, typing, abandoned = 0, 1, 2
	var line atomic.Int32
	err := send(state.terminal, submitted(summaryRequest), func() error {
		generation, err := state.agents.free()
		if err != nil {
			return err
		}
		if !line.CompareAndSwap(waiting, typing) {
			return context.DeadlineExceeded
		}
		g.generation, g.since = generation, time.Now()
		return nil
	})
	if err != nil && !line.CompareAndSwap(waiting, abandoned) {
		return ErrLineUncertain
	}
	return err
}

// awaitSummary returns nil once the agent's summary is finished and the switch has begun.
func (p *Picker) awaitSummary(ctx context.Context, slug, root string, state *SessionState, g *guidedSwitch) error {
	poll := time.NewTicker(p.summary.poll)
	defer poll.Stop()
	limit := time.NewTimer(p.summary.limit)
	defer limit.Stop()
	var last os.FileInfo
	var still time.Time
	for {
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-limit.C:
			return ErrSwitchTimeout
		case <-poll.C:
		}
		if !p.answering(slug, state, g) {
			return ErrSwitchAgentStopped
		}
		if checkHandoff(root, state, session.Manifest{}, g.since) != nil {
			last = nil
			continue
		}
		info, err := os.Lstat(sessionpaths.Handoff(root))
		if err != nil {
			last = nil
			continue
		}
		if last == nil || info.Size() != last.Size() || !info.ModTime().Equal(last.ModTime()) {
			last, still = info, time.Now()
		}
		calling := state.escalating(g)
		finished, reports := state.agents.turnEndedSince(g.since)
		if !reports || calling {
			finished = time.Since(still) >= p.summary.quiet
		}
		if !finished {
			continue
		}
		if _, err := state.agents.free(); err != nil && !calling {
			continue
		}
		if !state.advance(g, status.SwitchWriting, status.SwitchSwitching) {
			return context.Canceled
		}
		return nil
	}
}

// escalating is whether the agent is still waiting in an escalate call, which
// keeps its turn from ending.
func (s *SessionState) escalating(g *guidedSwitch) bool {
	s.mu.Lock()
	at, ends := g.escalatedAt, g.escalateEnds
	s.mu.Unlock()
	return !at.IsZero() && time.Now().Before(ends) && s.agents.inTurnSince(at)
}

// answering is whether the run that got the line is still there.
func (p *Picker) answering(slug string, state *SessionState, g *guidedSwitch) bool {
	return p.sessions.BySlug(slug) == state && state.alive() && state.agents.runs(g.generation)
}

func (p *Picker) switchNow(ctx context.Context, slug, root string, state *SessionState, g *guidedSwitch, picked assembly.Draft) error {
	m, err := session.Load(root)
	if err != nil {
		return err
	}
	draft := p.draft(m, nil, nil)
	draft.Repos, draft.Upgrades, draft.AllowEmpty = picked.Repos, picked.Upgrades, picked.AllowEmpty
	assembler := p.assembler
	assembler.Cfg = p.cfg.Snapshot()
	assembler.BeforeEscalation = func(current session.Manifest) error {
		if !p.answering(slug, state, g) {
			return ErrSwitchAgentStopped
		}
		// Cloning takes minutes, and the agent may have been given more to do.
		if _, err := state.agents.free(); err != nil && !state.escalating(g) {
			return err
		}
		return checkHandoff(root, state, current, g.since)
	}
	err = assembler.Confirm(ctx, root, draft, true, progressTo(p.events, slug))
	// A failed switch can still have kept the repositories it finished.
	p.sessions.RepositoriesChanged(root)
	return err
}

// endSwitch leaves only a failure on show, and answers an agent that called
// escalate meanwhile.
func (p *Picker) endSwitch(state *SessionState, root string, g *guidedSwitch, switched bool, failure error, release func()) {
	// A stopping daemon still waits for the rest of this.
	p.running.Add(1)
	defer p.running.Done()
	// Freed first, so a try again made the moment a failure shows isn't refused.
	g.cancel()
	release()
	state.mu.Lock()
	escalated := g.escalated
	if failure != nil {
		g.phase, g.reason = status.SwitchFailed, failure.Error()
	} else if state.guided == g {
		state.guided = nil
	}
	state.mu.Unlock()
	if escalated && !switched {
		_ = assembly.Cancel(root, true)
	}
	close(g.done)
	p.sessions.Touch()
}

// CancelSwitch ends the wait for a summary, or dismisses a failed switch. It
// returns once the session is free, and refuses once the switch has begun.
func (p *Picker) CancelSwitch(slug string) error {
	state, _, err := p.root(slug)
	if err != nil {
		return err
	}
	state.mu.Lock()
	g := state.guided
	if g == nil {
		state.mu.Unlock()
		return nil
	}
	if g.running() && g.phase != status.SwitchWriting {
		state.mu.Unlock()
		return ErrSwitchStarted
	}
	state.guided = nil
	state.mu.Unlock()
	g.cancel()
	<-g.done
	return nil
}
