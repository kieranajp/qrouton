package core

import (
	"context"
	"os"
	"strings"
	"sync"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// Picker is the second step over a live session, serving the agent and header
// escalation actions as well as the add-repos button.
type Picker struct {
	cfg       *config.Config
	sessions  *Sessions
	repos     *Repositories
	events    Events
	assembler assembly.Assembler

	// ctx ends every add when the core shuts down.
	ctx       context.Context
	mu        sync.Mutex
	decisions sync.Mutex
	adding    map[string]context.CancelCauseFunc
	running   sync.WaitGroup
}

func newPicker(ctx context.Context, cfg *config.Config, reg *Sessions, repos *Repositories, events Events, signal func(string)) *Picker {
	return &Picker{cfg: cfg, sessions: reg, repos: repos, events: events,
		assembler: assembly.Assembler{Cfg: cfg, Signal: signal},
		ctx:       ctx, adding: map[string]context.CancelCauseFunc{}}
}

// Escalate opens a persistent escalation picker from the session header. An
// RPI session can race a stale page click and is already at the destination.
func (p *Picker) Escalate(slug string) error {
	state, root, err := p.root(slug)
	if err != nil {
		return err
	}
	m, err := session.Load(root)
	if err != nil {
		return err
	}
	if m.EffectiveMode() != session.ModeAssistant {
		return nil
	}
	state.RequestPicker(workbench.PickerRequest{SessionRoot: root})
	p.sessions.Touch()
	return nil
}

// Load is what the picker draws itself from: the branch anything added joins,
// and the rows the session holds. A held row is never composed again, but a
// reference one can be named in the answer's upgrades.
func (p *Picker) Load(slug string) (*qroutonv1.PickerFields, error) {
	_, root, err := p.root(slug)
	if err != nil {
		return nil, err
	}
	m, err := session.Load(root)
	if err != nil {
		return nil, err
	}
	held := make([]*qroutonv1.HeldRepo, 0, len(m.Repos))
	for _, r := range m.Repos {
		held = append(held, &qroutonv1.HeldRepo{
			Id:     (github.Repo{Org: r.Org, Name: r.Name}).ID(),
			Role:   string(r.Role.Effective()),
			Base:   r.BaseBranch,
			Locked: true,
		})
	}
	return &qroutonv1.PickerFields{Branch: m.Branch(), Repos: held}, nil
}

// Confirm answers the escalation requestID names, or makes a plain add when it
// is empty, even while an escalation waits on the session.
func (p *Picker) Confirm(ctx context.Context, slug, requestID string, in *qroutonv1.PickerInput) error {
	return p.ConfirmFor(ctx, slug, requestID, in, false)
}

func (p *Picker) ConfirmFor(ctx context.Context, slug, requestID string, in *qroutonv1.PickerInput, requireSummary bool) error {
	state, root, err := p.root(slug)
	if err != nil {
		return err
	}
	ctx, done, err := p.begin(ctx, root)
	if err != nil {
		return err
	}
	defer done()
	m, escalation, err := p.snapshot(root, state, requestID)
	if err != nil {
		return err
	}
	assembler := p.assembler
	if escalation != nil {
		assembler.BeforeEscalation = func(current session.Manifest) error {
			// Cancellation reaches disk before its pending request is cleared.
			if current.Escalation != nil && (m.Escalation == nil || *current.Escalation != *m.Escalation) {
				return ErrPickerStale
			}
			if _, err := pendingFor(state, requestID); err != nil || !requireSummary {
				return err
			}
			return checkHandoff(root, state, m)
		}
		if err := assembler.BeforeEscalation(m); err != nil {
			return err
		}
	}
	draft := p.draft(m, escalation, in)
	draft.AllowEmpty = requireSummary && escalation != nil && len(in.GetRepos()) == 0 && len(in.GetUpgrades()) == 0
	if problems := assembly.CheckAdditions(m, draft); len(problems) > 0 {
		return draftRefused(problems[0])
	}
	assembler.Cfg = p.cfg.Snapshot()
	err = assembler.Confirm(ctx, root, draft, escalation != nil, progressTo(p.events, slug))
	// A failed or cancelled add can still have kept the repositories it finished.
	p.sessions.RepositoriesChanged(root)
	if err != nil {
		return err
	}
	state.ClearPickerIf(requestID)
	return nil
}

func (p *Picker) snapshot(root string, state *SessionState, id string) (session.Manifest, *workbench.PickerRequest, error) {
	p.decisions.Lock()
	defer p.decisions.Unlock()
	req, err := pendingFor(state, id)
	if err != nil {
		return session.Manifest{}, nil, err
	}
	m, err := session.Load(root)
	return m, req, err
}

// pendingFor is the escalation requestID names, nil for a plain add.
func pendingFor(state *SessionState, requestID string) (*workbench.PickerRequest, error) {
	if requestID == "" {
		return nil, nil
	}
	pending := state.PendingPicker()
	if pending == nil || pending.ID != requestID {
		return nil, ErrPickerStale
	}
	return pending, nil
}

// begin registers an add for root, refusing a second while the first runs. Its
// context ends with the caller's or the core's, whichever ends first.
func (p *Picker) begin(ctx context.Context, root string) (context.Context, func(), error) {
	p.mu.Lock()
	defer p.mu.Unlock()
	if _, ok := p.adding[root]; ok {
		return nil, nil, ErrAddRunning
	}
	if err := p.ctx.Err(); err != nil {
		return nil, nil, err
	}
	ctx, cancel := context.WithCancelCause(ctx)
	unlink := context.AfterFunc(p.ctx, func() { cancel(nil) })
	p.adding[root] = cancel
	p.running.Add(1)
	return ctx, func() {
		unlink()
		cancel(nil)
		p.mu.Lock()
		delete(p.adding, root)
		p.mu.Unlock()
		p.running.Done()
	}, nil
}

// Abort cancels slug's running add and reports whether one was running. That
// add's Confirm returns after its cleanup.
func (p *Picker) Abort(slug string) (bool, error) {
	_, root, err := p.root(slug)
	if err != nil {
		return false, err
	}
	p.mu.Lock()
	defer p.mu.Unlock()
	cancel, ok := p.adding[root]
	if ok {
		cancel(ErrAddCancelled)
	}
	return ok, nil
}

// stop cancels every running add and waits for each to return.
func (p *Picker) stop() {
	p.mu.Lock()
	for _, cancel := range p.adding {
		cancel(nil)
	}
	p.mu.Unlock()
	p.running.Wait()
}

// Cancel records a cancellation for the escalation requestID names. A plain add,
// or an escalation already gone, leaves nothing to record.
func (p *Picker) Cancel(slug, requestID string) error {
	state, root, err := p.root(slug)
	if err != nil {
		return err
	}
	p.decisions.Lock()
	defer p.decisions.Unlock()
	if escalation, _ := pendingFor(state, requestID); escalation == nil {
		return nil
	}
	if err := assembly.Cancel(root, true); err != nil {
		return err
	}
	state.ClearPickerIf(requestID)
	p.sessions.Touch()
	return nil
}

// draft is the session's own description of itself plus the rows just picked: the
// picker has no name, ticket or mode field, so those come from the manifest. An
// escalation is the exception — it proposes a name for the work it is escalating
// to, and the prefix a first branch is cut with.
func (p *Picker) draft(m session.Manifest, escalation *workbench.PickerRequest, in *qroutonv1.PickerInput) assembly.Draft {
	repos := p.repos.Select(in.GetRepos())
	name, prefix := m.DisplayName(), assembly.Prefixes()[0]
	upgrades := heldRefs(m, in.GetUpgrades())
	if escalation != nil {
		if proposed := strings.TrimSpace(escalation.Name); proposed != "" {
			name = proposed
		}
		if proposed := strings.TrimSpace(escalation.Prefix); proposed != "" {
			prefix = proposed
		}
	}
	return assembly.Draft{Name: name, Description: m.Description, Ticket: m.TicketURL,
		Prefix: prefix, Mode: m.EffectiveMode(), Repos: repos, Upgrades: upgrades}
}

// heldRefs keeps the ids naming a reference repository the session holds, once
// each. They resolve against the manifest rather than the cached repository list,
// so a page a refresh behind still names the rows the session actually reads.
func heldRefs(m session.Manifest, ids []string) []session.RepoRef {
	byID := make(map[string]session.RepoRef, len(m.Repos))
	for _, r := range m.Repos {
		if r.Role.Effective() != session.RepoRoleReference {
			continue
		}
		byID[(github.Repo{Org: r.Org, Name: r.Name}).ID()] = session.RepoRef{Org: r.Org, Name: r.Name}
	}
	refs := make([]session.RepoRef, 0, len(ids))
	for _, id := range ids {
		if ref, ok := byID[id]; ok {
			refs = append(refs, ref)
			delete(byID, id)
		}
	}
	return refs
}

func (p *Picker) root(slug string) (*SessionState, string, error) {
	state := p.sessions.BySlug(slug)
	root := state.Root()
	if root == "" {
		return nil, "", UnknownSession(slug)
	}
	return state, root, nil
}

func checkHandoff(root string, state *SessionState, m session.Manifest) error {
	path := sessionpaths.Handoff(root)
	info, err := os.Lstat(path)
	if err != nil || !info.Mode().IsRegular() || info.ModTime().Before(state.startedAt) || (m.Escalation != nil && !info.ModTime().After(m.Escalation.At)) {
		return ErrMissingHandoff
	}
	summary, err := os.ReadFile(path)
	if err != nil || strings.TrimSpace(string(summary)) == "" {
		return ErrMissingHandoff
	}
	return nil
}
