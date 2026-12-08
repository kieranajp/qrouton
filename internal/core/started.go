package core

import (
	"cmp"
	"slices"
	"time"

	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/status"
)

// StartedScope is whose starts a caller may see. The zero value sees only
// starts that sent no Origin, so a caller that forgets to scope sees less.
type StartedScope struct {
	Origin    string
	AnyOrigin bool
}

func (s StartedScope) sees(record *session.StartRecord) bool {
	if record == nil || record.Via != session.StartViaBrowser {
		return false
	}
	return s.AnyOrigin || record.Origin == s.Origin
}

// StartedSession is one session the browser endpoint started, as its client reads it.
type StartedSession struct {
	Slug        string              `json:"slug"`
	Name        string              `json:"name"`
	Repo        string              `json:"repo"`
	Path        string              `json:"path"`
	Commit      string              `json:"commit"`
	Branch      string              `json:"branch"`
	CreatedAt   time.Time           `json:"createdAt"`
	State       string              `json:"state"`
	Stage       string              `json:"stage"`
	Unread      bool                `json:"unread"`
	PullRequest *status.PullRequest `json:"pullRequest"`
}

// startedPulls has no way to ask GitHub, so a poll can never cost a refresh.
type startedPulls interface {
	rows(root string) status.PullRequestList
}

type startedSources struct {
	root  string
	pulls startedPulls
}

// ListStarted is every started session scope sees, newest first.
func (a *Assembly) ListStarted(scope StartedScope) ([]StartedSession, error) {
	manifests, err := session.Scan(a.started.root)
	if err != nil {
		return nil, err
	}
	snapshots := a.sessions.agentActivitySnapshots()
	out := []StartedSession{}
	seen := map[string]bool{}
	for _, m := range manifests {
		if seen[m.Slug] || !scope.sees(m.Start) {
			continue
		}
		seen[m.Slug] = true
		if started, err := a.startedSession(m.Slug, scope, snapshots); err == nil {
			out = append(out, started)
		}
	}
	slices.SortFunc(out, func(x, y StartedSession) int {
		if c := y.CreatedAt.Compare(x.CreatedAt); c != 0 {
			return c
		}
		return cmp.Compare(x.Slug, y.Slug)
	})
	return out, nil
}

// GetStarted is one started session. A slug scope cannot see fails exactly as
// one that does not exist, so a listed origin cannot probe for another's.
func (a *Assembly) GetStarted(slug string, scope StartedScope) (StartedSession, error) {
	return a.startedSession(slug, scope, a.sessions.agentActivitySnapshots())
}

func (a *Assembly) startedSession(slug string, scope StartedScope, snapshots map[string]agentActivitySnapshot) (StartedSession, error) {
	root, err := a.sessions.validatedRoot(slug)
	if err != nil {
		return StartedSession{}, UnknownSession(slug)
	}
	m, err := session.Load(root)
	if err != nil || m.Slug != slug || !scope.sees(m.Start) {
		return StartedSession{}, UnknownSession(slug)
	}
	out := StartedSession{Slug: m.Slug, Name: m.DisplayName(), Path: m.Start.Path, Commit: m.Start.Commit,
		Branch: m.Branch(), CreatedAt: m.CreatedAt.UTC(), State: startedUnloaded}
	if len(m.Repos) > 0 {
		out.Repo = m.Repos[0].Org + "/" + m.Repos[0].Name
	}
	var live status.Stages
	if state := a.sessions.BySlug(slug); state != nil {
		out.State = startedStopped
		if state.alive() {
			snapshot := snapshots[slug]
			summary := agentSummary(snapshot)
			out.State = startedState(summary)
			out.Unread = summary.Attention == status.AgentAttentionUnread
			if summary.Running {
				live = status.StagesFor(snapshot.LiveTypes)
			}
		}
	}
	marks := status.StagesOf(root, m)
	out.Stage = status.Stages{Research: live.Research || marks.Research, Plan: live.Plan || marks.Plan,
		Implement: live.Implement || marks.Implement}.Latest()
	if pulls := a.started.pulls.rows(root).Items; len(pulls) > 0 {
		first := pulls[0]
		out.PullRequest = &first
	}
	return out, nil
}

// startedState folds a live session's root agent into the four states the rail draws.
func startedState(summary status.AgentSummary) string {
	if !summary.Running {
		return startedIdle
	}
	switch summary.State {
	case agentStateNeedsYou:
		return startedNeedsYou
	case agentStateYourTurn:
		return startedYourTurn
	case agentStateWorking, agentStateWaitingAgents, "":
		return startedWorking
	}
	return startedIdle
}
