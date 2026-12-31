package core

import (
	"cmp"
	"slices"
	"strings"
)

// RunningSession is what a restart would stop in one session.
type RunningSession struct {
	Slug string
	// Agents counts the session's own agent and that one's helpers, and Working
	// those in the middle of something.
	Agents, Working int
	// State is the session's own agent's, and empty without one.
	State  string
	Shells int
	// Commands names each command that is still going.
	Commands []string
}

// Running answers every session with an agent, a shell or a command in it.
func (c *Core) Running() []RunningSession {
	found := map[string]*RunningSession{}
	session := func(slug string) *RunningSession {
		if found[slug] == nil {
			found[slug] = &RunningSession{Slug: slug}
		}
		return found[slug]
	}
	for _, state := range c.Sessions.all() {
		if state.alive() {
			session(state.Slug()).count(state.agents.snapshot(), state.agents.state())
		}
	}
	type tab struct {
		seq int
		RunningSession
	}
	var tabs []tab
	c.Windows.each(func(_ string, window *agentWindow) {
		terminal, ok := window.terminal()
		if !ok || window.session == nil || terminal.process == nil || terminal.process.Done() {
			return
		}
		one := RunningSession{Slug: window.session.Slug()}
		if terminal.foreground {
			one.Shells = 1
		} else {
			one.Commands = []string{cmp.Or(window.opts.CommandName, window.opts.Label)}
		}
		tabs = append(tabs, tab{window.seq, one})
	})
	slices.SortFunc(tabs, func(a, b tab) int { return cmp.Compare(a.seq, b.seq) })
	for _, tab := range tabs {
		in := session(tab.Slug)
		in.Shells += tab.Shells
		in.Commands = append(in.Commands, tab.Commands...)
	}
	running := make([]RunningSession, 0, len(found))
	for _, session := range found {
		running = append(running, *session)
	}
	slices.SortFunc(running, func(a, b RunningSession) int { return strings.Compare(a.Slug, b.Slug) })
	return running
}

// count takes the agents of a live session. A runner that has yet to announce
// itself has no record, and is still one agent.
func (r *RunningSession) count(snapshot agentActivitySnapshot, activity string) {
	for _, record := range snapshot.Records {
		if record.Generation != snapshot.Generation || !record.FinishedAt.IsZero() {
			continue
		}
		r.Agents++
		if record.Root {
			r.State = record.State
		}
		if record.State == agentStateWorking || record.State == agentStateWaitingAgents {
			r.Working++
		}
	}
	if r.State == "" {
		r.Agents++
		r.State = agentStateFor(activity)
		if r.State == agentStateWorking {
			r.Working++
		}
	}
}
