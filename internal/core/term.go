package core

// Term is the conversation terminals' Go half; a page calls these methods over
// the Wails bridge, naming the terminal it draws. A terminal's child is a
// session's agent supervisor, so its stdio is the PTY that runner inherits.
type Term struct {
	sessions *Sessions
	events   Events

	exited func(state *SessionState, code int)
}

func newTerm(reg *Sessions, events Events) *Term {
	return &Term{sessions: reg, events: events}
}

// whenChildExits registers what happens once a conversation's process ends. Set
// it before the page can call Attach.
func (t *Term) whenChildExits(f func(state *SessionState, code int)) { t.exited = f }

func (t *Term) Attach(id string, from *uint64, deliver Deliver) error {
	state, ok := t.sessions.ByTerminal(id)
	if !ok {
		return noSuchTerminal(id)
	}
	return state.attach(from, deliver)
}

// CatchUp sends a client that fell behind a conversation what it still holds.
func (t *Term) CatchUp(id string, fill Fill) error {
	state, ok := t.sessions.ByTerminal(id)
	if !ok {
		return noSuchTerminal(id)
	}
	return state.output.catchUp(state.exitCode, fill)
}

func (t *Term) Drive(id string, size Size) error {
	state, ok := t.sessions.ByTerminal(id)
	if !ok {
		return noSuchTerminal(id)
	}
	return state.drive(t.events, t.exited, size)
}

func (t *Term) Write(id string, data []byte) error {
	state, ok := t.sessions.ByTerminal(id)
	if !ok {
		return noSuchTerminal(id)
	}
	return state.write(data)
}

func (t *Term) Resize(id string, cols, rows int) error {
	state, ok := t.sessions.ByTerminal(id)
	if !ok {
		return nil
	}
	return state.resize(cols, rows)
}

// startHidden starts a session's agent at the default size, for a session no
// page shows yet. The first driver sizes it.
func (t *Term) startHidden(state *SessionState) error {
	return state.startIdle(t.events, t.exited, DefaultSize)
}
