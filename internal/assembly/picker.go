package assembly

import (
	"context"
	"errors"
	"strings"
	"time"

	"github.com/kieranajp/qrouton/internal/session"
)

// Confirm records repositories, work details, mode, and escalation atomically.
func (a Assembler) Confirm(ctx context.Context, dir string, d Draft, escalate bool, progress session.ProgressFunc) error {
	// Loaded here, not carried in: a picker can sit open for half an hour while
	// the workbench keeps rewriting the manifest underneath it.
	m, err := session.Load(dir)
	if err != nil {
		return err
	}
	branch := branchFor(m, d)
	if err := a.takeUp(ctx, dir, d, branch, progress); err != nil {
		return err
	}
	// Composed outside the update: cloning takes minutes, and no other process
	// may be kept off the manifest for them.
	composed, err := session.ComposeRepos(ctx, a.Cfg, m, d.Repos, branch, progress)
	if err == nil && escalate && a.BeforeEscalation != nil {
		err = a.BeforeEscalation()
	}
	if err != nil {
		if len(composed.Repos) == len(m.Repos) {
			return err
		}
		// Completed checkouts must be discoverable so a retry keeps their work, and
		// the agent hears of them now: a retry's notice names only what it adds.
		var kept session.Manifest
		merged := session.UpdateManifest(dir, func(out session.Manifest) (session.Manifest, error) {
			kept = session.MergeRepos(out, composed.Repos)
			return kept, nil
		})
		if merged == nil {
			_ = session.QueueAgentNotice(dir, repositoryNotice(m, kept))
		}
		return errors.Join(err, merged)
	}
	var updated session.Manifest
	if err := session.UpdateManifest(dir, func(out session.Manifest) (session.Manifest, error) {
		out = session.MergeRepos(out, composed.Repos)
		out.Name, out.Description, out.TicketURL = d.Name, d.Description, d.Ticket
		if escalate {
			out.Mode = session.ModeRPI
			out.Escalation = &session.EscalationOutcome{Status: session.EscalationConfirmed, At: time.Now()}
		}
		updated = out
		return out, nil
	}); err != nil {
		return err
	}
	unrouted := unroutedNotice(a.Cfg, m, updated)
	if !escalate {
		notice := strings.TrimSpace(repositoryNotice(m, updated) + " " + unrouted)
		_ = session.QueueAgentNotice(dir, notice)
		return nil
	}
	_ = session.QueueAgentNotice(dir, unrouted)
	if a.Signal != nil {
		// Best-effort: the supervisor replaces the assistant with a fresh
		// orchestrator; with no supervisor, the mode takes effect next launch.
		a.Signal(dir)
	}
	return nil
}

// takeUp records upgraded checkouts before cloning additions can fail.
func (a Assembler) takeUp(ctx context.Context, dir string, d Draft, branch string, progress session.ProgressFunc) error {
	if len(d.Upgrades) == 0 {
		return nil
	}
	m, err := session.Load(dir)
	if err != nil {
		return err
	}
	if err := session.UpgradeRepos(ctx, a.Cfg, m, d.Upgrades, branch, progress); err != nil {
		return err
	}
	return session.UpdateManifest(dir, func(m session.Manifest) (session.Manifest, error) {
		return session.ApplyUpgrades(m, d.Upgrades, branch)
	})
}

// Cancel records only an escalation outcome; add-repository cancellation needs no record.
func Cancel(dir string, escalate bool) error {
	if !escalate {
		return nil
	}
	return session.UpdateManifest(dir, func(m session.Manifest) (session.Manifest, error) {
		m.Escalation = &session.EscalationOutcome{Status: session.EscalationCancelled, At: time.Now()}
		return m, nil
	})
}
