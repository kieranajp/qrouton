// Package workbench is the port the agent's window tools are driven through,
// and the client that reaches the desktop process over its control socket.
// Nothing here links a webview.
package workbench

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"time"

	"github.com/kieranajp/qrouton/internal/markdown"
)

// WindowKind is what a tab holds: a running command, text a process has
// already finished producing, or the session's Overview.
type WindowKind string

const (
	KindTerminal WindowKind = "terminal"
	KindDocument WindowKind = "document"
	KindOverview WindowKind = "overview"
)

// WindowIcon names the icon a tab draws before its label. Empty draws none.
type WindowIcon string

const (
	IconCommand  WindowIcon = "command"
	IconDocument WindowIcon = "document"
	IconShell    WindowIcon = "shell"
	IconTree     WindowIcon = "tree"
)

// DocumentFormat is how a document window renders its text. The caller
// declares it; empty is plain text, and nothing infers it from the content.
type DocumentFormat string

const (
	FormatDiff     DocumentFormat = "diff"
	FormatAssets   DocumentFormat = "assets"
	FormatMarkdown DocumentFormat = "markdown"
)

// DocumentLimit is where a document stops being one. Above it the editor gets
// the file rather than a window holding a copy of it, and a window already
// holding one stops following it.
const DocumentLimit = 1 << 20

func FormatFor(name string) (DocumentFormat, bool) {
	if markdown.IsFilename(name) {
		return FormatMarkdown, true
	}
	return "", false
}

// WindowOptions describes an agent-opened terminal or document.
// Source deduplicates document windows; Badge precedes Label in the tab.
type WindowOptions struct {
	Kind        WindowKind     `json:"kind"`
	Label       string         `json:"label"`
	Badge       string         `json:"badge,omitempty"`
	Icon        WindowIcon     `json:"icon,omitempty"`
	Source      string         `json:"source,omitempty"`
	Cwd         string         `json:"cwd,omitempty"`
	Command     []string       `json:"command,omitempty"`
	CommandName string         `json:"command_name,omitempty"`
	Content     string         `json:"content,omitempty"`
	Format      DocumentFormat `json:"format,omitempty"`
	Assets      []AssetRef     `json:"assets,omitempty"`
	Span        LineSpan       `json:"span,omitzero"`
	// Deck is a Markdown document whose frontmatter declares it slides. It rides
	// beside Format rather than replacing it, since a deck is still whatever
	// kind of artifact its path says it is.
	Deck bool `json:"deck,omitempty"`
	// Select changes the session's selected tab without requesting native focus.
	Select      bool `json:"select,omitempty"`
	Attention   bool `json:"attention,omitempty"`
	CloseOnExit bool `json:"close_on_exit,omitempty"`
}

// LineSpan is the part of a document the user should be looking at, in
// one-based source lines. A zero Line asks for the top of the file, and a
// Through below Line spans that line alone.
type LineSpan struct {
	Line    int `json:"line,omitempty"`
	Through int `json:"through,omitempty"`
}

// LineInterval is a source-mapped block visible in a rendered document.
type LineInterval struct {
	Line int `json:"line"`
	To   int `json:"to"`
}

// DocumentViewport is the measured source view of a rendered Markdown tab.
// Available distinguishes a measured empty viewport from one without geometry.
type DocumentViewport struct {
	Source    string         `json:"source"`
	Available bool           `json:"available"`
	Selected  bool           `json:"selected"`
	Intervals []LineInterval `json:"intervals"`
}

// UnmeasuredViewport is a viewport that reports nothing but its source, which
// is what a tab nobody is looking at answers with.
func UnmeasuredViewport(source string) *DocumentViewport {
	return &DocumentViewport{Source: source, Intervals: NoIntervals()}
}

// NoIntervals is the empty interval list. A nil slice marshals as JSON null,
// which reaches a .length on the page and takes the window down with it, so no
// viewport crossing the wire may carry one.
func NoIntervals() []LineInterval { return []LineInterval{} }

// Measured is v with its intervals guaranteed non-nil, and nil left as nil.
func (v *DocumentViewport) Measured() *DocumentViewport {
	if v != nil && v.Intervals == nil {
		v.Intervals = NoIntervals()
	}
	return v
}

// Bounds reports the span as a closed line range, and false when it names no
// line at all.
func (s LineSpan) Bounds() (first, last int, ok bool) {
	if s.Line < 1 {
		return 0, 0, false
	}
	if s.Through < s.Line {
		return s.Line, s.Line, true
	}
	return s.Line, s.Through, true
}

type AssetSelection struct {
	CurrentIndex int    `json:"currentIndex"`
	Count        int    `json:"count"`
	Revision     uint64 `json:"revision"`
}

type TerminalState struct {
	Status   string `json:"status"`
	ExitCode *int   `json:"exit_code"`
}

type WindowRead struct {
	Text     string
	Terminal *TerminalState
}

type WindowHost interface {
	FocusAsset(ctx context.Context, id string, index int) (AssetSelection, error)
	Open(ctx context.Context, opts WindowOptions) (id string, err error)
	Close(ctx context.Context, id string) error
	// Read returns a terminal window's output with escape sequences stripped, or
	// a document window's content; full is the whole buffer, not the last screen.
	Read(ctx context.Context, id string, full bool) (WindowRead, error)
	// Viewport returns nil for windows without a source-mapped Markdown view.
	Viewport(ctx context.Context, id string) (*DocumentViewport, error)
	// Exists reports whether a window is still open, so a caller's registry can
	// tell "you closed it" from a transport failure.
	Exists(ctx context.Context, id string) (bool, error)
	List(ctx context.Context) ([]string, error)
	// Picker asks for the repository picker over a session. It queues on that
	// session rather than raising anything, so a background agent's escalation
	// does not take the screen from whatever the user is watching.
	Picker(ctx context.Context, req PickerRequest) error
}

// PickerRequest expires agent requests at Deadline; direct user requests have no deadline.
// ID is stamped by the workbench when the request is queued; a sender's is ignored.
type PickerRequest struct {
	ID          string    `json:"id,omitempty"`
	SessionRoot string    `json:"session_root"`
	Name        string    `json:"name,omitempty"`
	Prefix      string    `json:"prefix,omitempty"`
	Deadline    time.Time `json:"deadline,omitempty"`
}

// Handle identifies a running desktop process across the exec boundary.
type Handle struct {
	Socket      string `json:"socket"`
	SessionRoot string `json:"session_root"`
}

// Marshal spells a backslash \u005c, since Git's shell on Windows halves a doubled
// one in the hook commands this is quoted into.
func (h Handle) Marshal() string {
	b, _ := json.Marshal(h)
	return strings.ReplaceAll(string(b), `\\`, `\u005c`)
}

func ParseHandle(s string) (Handle, error) {
	var h Handle
	if err := json.Unmarshal([]byte(s), &h); err != nil {
		return Handle{}, fmt.Errorf("%s: %w", handleParseError, err)
	}
	if h.Socket == "" || h.SessionRoot == "" {
		return Handle{}, fmt.Errorf("%w: %q", ErrHandleIncomplete, s)
	}
	return h, nil
}

// WindowHost resolves the handle to a control-socket client. Nothing is dialled
// here, so there is nothing to fail: ParseHandle already refused a handle
// without a socket.
func (h Handle) WindowHost() WindowHost {
	return newClient(h.Socket)
}

// WithEnv returns env with key set to value, replacing any existing entry.
func WithEnv(env []string, key, value string) []string {
	out := WithoutEnv(env, key)
	return append(out, key+envKeyValueSep+value)
}

func WithoutEnv(env []string, key string) []string {
	prefix := key + envKeyValueSep
	out := make([]string, 0, len(env))
	for _, item := range env {
		if !strings.HasPrefix(item, prefix) {
			out = append(out, item)
		}
	}
	return out
}
