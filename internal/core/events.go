package core

import "github.com/kieranajp/qrouton/internal/status"

// Events is everything the core tells its clients, one method per event, so a
// client that misses one does not compile. Each call returns without waiting
// for delivery, which lets a caller hold a lock that orders its events.
type Events interface {
	Ollama(OllamaStatus)
	Dashboard(DashboardStatus)
	Chrome(status.Fields)
	AgentTree(slug string, tree status.AgentTree)
	WindowsOpened(Surfaces)
	WindowContent(id string, doc Document)
	WindowDiagram(id string, diagram RenderedDiagram)
	TerminalOutput(kind TerminalKind, id string, out Output)
	TerminalRetired(id string)
	TerminalExit(kind TerminalKind, id string, code int)
	RepositoryRefresh(RefreshEvent)
	AssemblyProgress(ProgressEvent)
	AssemblyRequested(ticket string, pending func() string)
	OrgsChanged(orgs []string)
	UIScale(scale int)
	Update(UpdateState)
}

// TerminalKind says which pane a terminal's output is drawn in.
type TerminalKind int

const (
	TerminalConversation TerminalKind = iota + 1
	TerminalTab
)

// Output is one stretch of a terminal's output. Offset is where Data starts in
// everything the terminal has written.
type Output struct {
	Data   []byte
	Offset uint64
	Replay bool
	// Modes goes before a replay's Data, for what the ring no longer sets.
	Modes string
	// First marks a running process's replay to its first driver, whose page
	// answers the queries in it as if live.
	First bool
	// Reset is a replay that does not continue from the offset asked for, or
	// from what an attach already sent. On live output it means bytes were skipped.
	Reset    bool
	ExitCode *int
}

type Size struct{ Cols, Rows int }

// Fill sends a client the live output it is owed. next reads at most limit
// bytes from an offset and reports whether more are held after them. It runs
// under the terminal's output lock.
type Fill func(next func(from uint64, limit int) (out Output, more bool))

// Deliver hands a replay to the client that attached, and reports whether a
// live stream of that client took it.
type Deliver func(Output) bool
