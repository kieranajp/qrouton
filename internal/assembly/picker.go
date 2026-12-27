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
	if err != nil && len(composed.Repos) == len(m.Repos) {
		return err
	}
	var updated session.Manifest
	merged := session.UpdateManifest(dir, func(out session.Manifest) (session.Manifest, error) {
		updated = session.MergeRepos(out, composed.Repos)
		if err == nil && escalate && a.BeforeEscalation != nil {
			err = a.BeforeEscalation(out)
		}
		if err != nil {
			if len(composed.Repos) == len(m.Repos) {
				return out, err
			}
			// A refused switch still owns the checkouts that finished.
			return updated, nil
		}
		updated.Name, updated.Description, updated.TicketURL = d.Name, d.Description, d.Ticket
		if escalate {
			updated.Mode = session.ModeRPI
			updated.Escalation = &session.EscalationOutcome{Status: session.EscalationConfirmed, At: time.Now()}
		}
		return updated, nil
	})
	if merged != nil {
		if errors.Is(merged, err) {
			return merged
		}
		return errors.Join(err, merged)
	}
	if err != nil {
		_ = session.QueueAgentNotice(dir, repositoryNotice(m, updated))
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
		if m.EffectiveMode() != session.ModeAssistant {
			return m, nil
		}
		m.Escalation = &session.EscalationOutcome{Status: session.EscalationCancelled, At: time.Now()}
		return m, nil
	})
}
