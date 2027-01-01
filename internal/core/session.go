package core

import (
	"context"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"log"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/randomid"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
)

type SessionState struct {
	// terminal addresses the conversation PTY rather than the session, because
	// a window can attach to it before the supervisor is running.
	terminal     string
	agents       *agentActivity
	provider     string
	profile      string
	argv         []string
	env          []string
	sessionSlug  string
	sessionRoot  string
	statusReader status.Reader
	startedAt    time.Time
	scoped       bool
	// control is the session's own listener, and nil for a session whose control
	// arrives on the process socket instead.
	control io.Closer
	output  *outputStream

	mu              sync.Mutex
	stopped         bool
	windowsClosed   atomic.Bool
	bugReports      map[string]*bugReportRecord
	latestBugReport string
	process         *PTY
	// exit is nil until the supervisor exits of its own accord.
	exit           *int
	overviewWindow string
	// picker is the escalation waiting for the user to arrive at this session.
	// Agent requests expire with their caller; one opened by the user does not.
	picker *workbench.PickerRequest
	// guided is the user's own request to switch, until it ends or its failure is dismissed.
	guided *guidedSwitch
	// shells counts the shells the session has had rather than the ones still
	// open: a number freed by a close would name two terminals at once.
	shells int

	conversationMu sync.Mutex
	recorded       recordedConversation
	held           bool
}

type recordedConversation struct {
	generation   uint64
	conversation session.Conversation
}

// keepConversation records the root conversation a hook names, once per
// generation and change. A late hook from a runner already replaced is dropped,
// so it cannot rewrite a record the new runner's launch cleared.
func (s *SessionState) keepConversation(event workbench.AgentEventRequest) {
	if event.ConversationID == "" || event.AgentID != "" || s.Root() == "" {
		return
	}
	next := recordedConversation{event.Generation, session.Conversation{ID: event.ConversationID, Transcript: event.TranscriptPath}}
	s.agents.whileCurrent(event.Provider, event.Generation, func() {
		s.conversationMu.Lock()
		defer s.conversationMu.Unlock()
		if s.held || s.recorded == next {
			return
		}
		if session.RecordConversation(s.Root(), next.conversation) == nil {
			s.recorded = next
		}
	})
}

// holdConversation stops hooks rewriting the record, once any write already
// under way has finished.
func (s *SessionState) holdConversation() {
	s.conversationMu.Lock()
	defer s.conversationMu.Unlock()
	s.held = true
}

// RequestPicker queues an escalation on this session under a fresh id. A later
// request replaces an earlier one: both pollers then read the one stanza the
// confirm writes. An agent asked to write its summary has its answer coming, so
// its request joins that switch.
func (s *SessionState) RequestPicker(req workbench.PickerRequest) {
	req.ID = randomid.Hex(pickerIDBytes)
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.guided.running() {
		s.guided.escalated, s.guided.escalatedAt, s.guided.escalateEnds = true, time.Now(), req.Deadline
		return
	}
	s.guided = nil
	s.picker = &req
}

func (s *SessionState) PendingPicker() *workbench.PickerRequest {
	if s == nil {
		return nil
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.pendingPickerLocked()
}

func (s *SessionState) pendingPickerLocked() *workbench.PickerRequest {
	if s.picker == nil || (!s.picker.Deadline.IsZero() && !time.Now().Before(s.picker.Deadline)) {
		return nil
	}
	return s.picker
}

// ClearPickerIf clears the pending request only if it is the one id names, so
// an answer never takes a request that arrived after its picker opened.
func (s *SessionState) ClearPickerIf(id string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.picker != nil && s.picker.ID == id {
		s.picker = nil
	}
}

// Slug and Root tolerate a nil session, which is the window showing none. Both
// are fixed at construction, so neither takes the lock.
func (s *SessionState) Slug() string {
	if s == nil {
		return ""
	}
	return s.sessionSlug
}

func (s *SessionState) Root() string {
	if s == nil {
		return ""
	}
	return s.sessionRoot
}

// alive is whether the session still has a supervisor behind it. A session
// between add and a window's first start has no PTY yet and counts as alive:
// the window needs its terminal id to make that call.
func (s *SessionState) alive() bool {
	if s == nil {
		return false
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	return !s.stopped && (s.process == nil || !s.process.Done())
}

func (s *SessionState) admissionClosed() bool {
	if s == nil {
		return false
	}
	return s.windowsClosed.Load()
}

// drive sizes a running conversation, or starts it at the driver's size.
func (s *SessionState) drive(events Events, exited func(*SessionState, int), size Size) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.stopped {
		return noSuchTerminal(s.terminal)
	}
	if s.process == nil {
		return s.startLocked(events, exited, size)
	}
	if s.exit != nil || s.process.Done() {
		return nil
	}
	return s.process.Resize(size.Cols, size.Rows)
}

func (s *SessionState) attach(from *uint64, deliver Deliver) error {
	return s.output.attach(from, func(out Output) error {
		var err error
		if out.ExitCode, err = s.exitCode(); err != nil {
			return err
		}
		deliver(out)
		return nil
	})
}

// exitCode is nil while the supervisor runs, and an error once it was stopped.
func (s *SessionState) exitCode() (*int, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.stopped {
		return nil, noSuchTerminal(s.terminal)
	}
	if s.exit == nil {
		return nil, nil
	}
	code := *s.exit
	return &code, nil
}

// startIdle starts the supervisor at size unless one already runs, and never
// resizes a PTY a window may have sized first.
func (s *SessionState) startIdle(events Events, exited func(*SessionState, int), size Size) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.stopped || s.process != nil {
		return nil
	}
	return s.startLocked(events, exited, size)
}

func (s *SessionState) startLocked(events Events, exited func(*SessionState, int), size Size) error {
	unit := ""
	if s.scoped {
		unit = userscope.SessionUnit(s.Slug())
	}
	process, err := StartPTY(s.argv, s.env, s.Root(), unit, size.Cols, size.Rows)
	if err != nil {
		return err
	}
	s.process = process
	go process.Pump(
		func(b []byte) {
			s.agents.output()
			s.output.publish(b, func(out Output) { events.TerminalOutput(TerminalConversation, s.terminal, out) })
		},
		func(result processExit) { s.childExited(events, exited, result.code) },
	)
	return nil
}

func (s *SessionState) childExited(events Events, exited func(*SessionState, int), code int) {
	s.mu.Lock()
	stopped := s.stopped
	s.mu.Unlock()
	if stopped {
		return
	}
	s.recordExit(code)
	s.output.ordered(func() {
		s.mu.Lock()
		s.exit = &code
		s.mu.Unlock()
		events.TerminalExit(TerminalConversation, s.terminal, code)
	})
	if exited != nil {
		exited(s, code)
	}
}

// recordExit logs a death the workbench did not cause. A supervisor it stopped
// itself has nothing to explain, and a line plus a tail for every reload and
// every quit would rotate the one crash that mattered off the disk.
func (s *SessionState) recordExit(code int) {
	s.mu.Lock()
	stopped := s.stopped
	s.mu.Unlock()
	if stopped {
		return
	}
	var last string
	if code != 0 {
		last = s.output.ring.Text(false)
	}
	RecordAgentExit(s.Root(), s.provider, code, last)
}

// terminalReplies matches what a terminal writes on its own: focus and mouse
// reports, and answers to the runner's status, attribute, window and colour queries.
var terminalReplies = regexp.MustCompile(`^(?:\x1b\[[IO]|\x1b\[<\d+;\d+;\d+[Mm]|\x1b\[M...|\x1b\[\??\d+;\d+R|\x1b\[\d*n|\x1b\[[?>][\d;]*c|\x1b\[\??[\d;]*\$y|\x1b\[[\d;]*t|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1bP[^\x1b]*\x1b\\)+$`)

func (s *SessionState) write(data []byte) error {
	if !terminalReplies.Match(data) {
		s.agents.input()
	}
	s.mu.Lock()
	process := s.process
	s.mu.Unlock()
	if process == nil {
		return ErrTerminalNotStarted
	}
	return process.Write(data)
}

func (s *SessionState) size() *Size {
	s.mu.Lock()
	process := s.process
	s.mu.Unlock()
	if process == nil {
		return nil
	}
	return process.Size()
}

func (s *SessionState) resize(cols, rows int) error {
	s.mu.Lock()
	process := s.process
	s.mu.Unlock()
	if process == nil {
		return nil
	}
	return process.Resize(cols, rows)
}

// serve records the listener the session answers on, refusing once it has been
// stopped: a listener installed after teardown is one nobody will ever close.
func (s *SessionState) serve(control io.Closer) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.stopped {
		return false
	}
	s.control = control
	return true
}

// stop ends the session's supervisor and runner, waits for them, and closes the
// listener it was served on. Both are cleared under the lock, so neither can be
// torn down twice. An error means something may still write the conversation.
func (s *SessionState) stop() error {
	s.mu.Lock()
	s.stopped = true
	s.pruneBugReports(time.Now())
	process, control := s.process, s.control
	s.process, s.control = nil, nil
	s.mu.Unlock()
	var err error
	if process != nil {
		err = process.Stop()
	}
	if control != nil {
		_ = control.Close()
	}
	return err
}

type booting struct {
	root        func(slug string) string
	agent       func(AgentRequest) (AgentCommand, error)
	serve       func(state *SessionState, socket string) (io.Closer, error)
	shown       func(state *SessionState)
	presented   func(state *SessionState)
	teardown    func(state *SessionState)
	uncommitted func(sessionRoot string) ([]string, error)
	changes     func(ctx context.Context, sessionRoot string) (session.Changes, error)
	cleanup     func(sessionRoot string) error
	stickers    func() []session.Sticker
	profile     func(runnerID, profileID string) (config.RunnerProfile, bool)
	environ     func() []string
}

type sessionViews interface {
	Interests() []string
	FocusedOn(ctx context.Context, slug string, host bool) bool
	SessionClosed(slug string, replacing bool)
}

type Sessions struct {
	views sessionViews
	boot  booting
	// scoped starts each supervisor in a systemd user scope of its own.
	scoped bool
	// showMu serialises the check and the boot, so a doubled rail click cannot
	// put two supervisors on one session.
	showMu sync.Mutex
	// retiring refuses new processes while a successor daemon comes up.
	retiring  atomic.Bool
	reopening reopening
	// touched wakes the chrome poller, so a switch reaches the window at once
	// rather than on the next tick.
	touched chan struct{}

	mu      sync.Mutex
	seq     int
	slugs   map[string]*SessionState
	terms   map[string]*SessionState
	showing *SessionState
	// history is the order sessions were shown in, most recent last, so a failed
	// reboot can hand the window back to the one before it.
	history []*SessionState
	// rail retains user moves and missing slugs; new sessions prepend on polling.
	rail []string

	now    func() time.Time
	agents map[string]*agentActivity
	// trees pushes the shown session's agent tree; nil until the workbench runs.
	trees       *agentTrees
	repoChanges map[string]struct{}
	pullChanges map[string]struct{}

	placementShown atomic.Bool
}

func newSessions() *Sessions {
	return newSessionsWithActivity(time.Now)
}

func newSessionsWithActivity(now func() time.Time) *Sessions {
	return &Sessions{
		touched:     make(chan struct{}, 1),
		slugs:       map[string]*SessionState{},
		terms:       map[string]*SessionState{},
		now:         now,
		agents:      map[string]*agentActivity{},
		repoChanges: map[string]struct{}{},
		pullChanges: map[string]struct{}{},
	}
}

func (s *Sessions) watched() []*SessionState {
	states := []*SessionState{s.Current()}
	if s.views != nil {
		for _, slug := range s.views.Interests() {
			state := s.BySlug(slug)
			if (state != nil || slug == "") && !slices.Contains(states, state) {
				states = append(states, state)
			}
		}
	}
	return states
}

func (s *Sessions) closed(slug string) {
	if s.views != nil {
		s.views.SessionClosed(slug, false)
	}
}

// SessionView presents one session to its caller. A nil view follows the host.
type SessionView func(*SessionState)

func (s *Sessions) Show(slug string) error { return s.ShowFor(slug, nil) }

func (s *Sessions) ShowFor(slug string, view SessionView) error {
	if !s.BySlug(slug).alive() {
		if err := settled(); err != nil {
			return err
		}
	}
	s.showMu.Lock()
	defer s.showMu.Unlock()
	state := s.BySlug(slug)
	if state.alive() {
		s.present(state, view)
		return nil
	}
	// A supervisor that died left its state registered, and a pane drawn against
	// it reaches nothing.
	var fallback *SessionState
	var emptied bool
	var stopped error
	if state != nil {
		fallback, emptied, stopped = s.recycle(state)
	}
	root := s.boot.root(slug)
	if root == "" {
		if state != nil {
			s.closed(slug)
		}
		if emptied {
			s.reveal(fallback)
		}
		return UnknownSession(slug)
	}
	return s.replace(root, fallback, emptied, stopped, view)
}

// Reload restarts a session's supervisor and resumes the conversation, which is
// the way out of one that is wedged rather than dead. A supervisor left behind
// by a previous workbench is refused rather than killed.
func (s *Sessions) Reload(slug string) error { return s.ReloadFor(slug, nil) }

func (s *Sessions) ReloadFor(slug string, view SessionView) error {
	if err := settled(); err != nil {
		return err
	}
	s.showMu.Lock()
	defer s.showMu.Unlock()
	if s.retiring.Load() {
		return ErrShuttingDown
	}
	root := s.boot.root(slug)
	if root == "" {
		return UnknownSession(slug)
	}
	var fallback *SessionState
	var emptied bool
	var stopped error
	if state := s.BySlug(slug); state != nil {
		fallback, emptied, stopped = s.recycle(state)
	}
	return s.replace(root, fallback, emptied, stopped, view)
}

// ShowDashboard empties the window. Agents of every session keep running behind it.
func (s *Sessions) ShowDashboard() {
	s.showMu.Lock()
	defer s.showMu.Unlock()
	s.reveal(nil)
}

func (s *Sessions) Unload(slug string) error {
	s.showMu.Lock()
	defer s.showMu.Unlock()
	root, err := s.validatedRoot(slug)
	if err != nil {
		return err
	}
	manifest, err := session.Load(root)
	if err != nil || manifest.Slug != slug {
		return UnknownSession(slug)
	}
	state := s.BySlug(slug)
	if state == nil {
		return nil
	}
	_, wasShown, stopped := s.recycle(state)
	s.closed(slug)
	s.dropAgentActivity(slug)
	if wasShown {
		s.reveal(nil)
	} else {
		s.Touch()
	}
	return stopped
}

func validateSessionSlug(slug string) error {
	if slug == "" || slug == "." || slug == ".." || strings.ContainsAny(slug, `/\`) {
		return UnknownSession(slug)
	}
	return nil
}

func (s *Sessions) validatedRoot(slug string) (string, error) {
	if err := validateSessionSlug(slug); err != nil {
		return "", err
	}
	root := s.boot.root(slug)
	if root == "" || !directSessionRoot(root, slug) {
		return "", UnknownSession(slug)
	}
	return root, nil
}

func (s *Sessions) Reorder(slug, targetSlug string) error {
	if err := validateSessionSlug(slug); err != nil {
		return err
	}
	if err := validateSessionSlug(targetSlug); err != nil {
		return err
	}
	s.mu.Lock()
	from, to := slices.Index(s.rail, slug), slices.Index(s.rail, targetSlug)
	if from < 0 || to < 0 {
		s.mu.Unlock()
		if from < 0 {
			return UnknownSession(slug)
		}
		return UnknownSession(targetSlug)
	}
	if from == to {
		s.mu.Unlock()
		return nil
	}
	if from < to {
		copy(s.rail[from:to], s.rail[from+1:to+1])
	} else {
		copy(s.rail[to+1:from+1], s.rail[to:from])
	}
	s.rail[to] = slug
	s.mu.Unlock()
	s.Touch()
	return nil
}

// replace boots a session and puts it on screen, unless stopped says that its old
// runner may not have. A boot that fails after recycling had emptied the window
// hands the window back rather than leaving it on nothing.
func (s *Sessions) replace(root string, fallback *SessionState, emptied bool, stopped error, view SessionView) error {
	if s.views != nil {
		s.views.SessionClosed(slugFor(root), true)
	}
	var booted *SessionState
	err := stopped
	if err == nil {
		booted, err = s.start(root, "", "", true)
	}
	if err != nil {
		s.closed(slugFor(root))
		if emptied {
			s.reveal(fallback)
		}
		return err
	}
	if emptied && view != nil {
		s.reveal(booted)
		view(booted)
	} else {
		s.present(booted, view)
	}
	return nil
}

// SwitchProfile moves a session's conversation onto another profile of its
// runner and boots it there. A move that fails boots it back on the profile it had.
func (s *Sessions) SwitchProfile(slug, profileID string) error {
	return s.SwitchProfileFor(slug, profileID, nil)
}

func (s *Sessions) SwitchProfileFor(slug, profileID string, view SessionView) error {
	if err := settled(); err != nil {
		return err
	}
	s.showMu.Lock()
	defer s.showMu.Unlock()
	if s.retiring.Load() {
		return ErrShuttingDown
	}
	root, err := s.validatedRoot(slug)
	if err != nil {
		return err
	}
	manifest, err := session.Load(root)
	if err != nil || manifest.Slug != slug {
		return UnknownSession(slug)
	}
	if !launch.SwitchesProfiles(manifest.Runner) {
		return fmt.Errorf("%w: %q", ErrProfileUnswitchable, manifest.Runner)
	}
	if profileID == manifest.Profile {
		return nil
	}
	stateDir, err := s.stateDir(manifest.Runner, profileID)
	if err != nil {
		return err
	}
	if _, ok := s.conversationToMove(root, manifest); !ok {
		return ErrNoConversation
	}
	state := s.BySlug(slug)
	if state == nil {
		if pid, alive := session.AgentAlive(root); alive {
			return agentAlreadyRunning(slug, pid)
		}
	}
	var fallback *SessionState
	var emptied bool
	if state != nil {
		state.holdConversation()
		var stopped error
		if fallback, emptied, stopped = s.recycle(state); stopped != nil {
			return s.replace(root, fallback, emptied, stopped, view)
		}
	}
	// Read again once nothing can write it, so the copy and the boot name one conversation.
	conversation, ok := s.conversationToMove(root, manifest)
	if !ok {
		return errors.Join(ErrNoConversation, s.replace(root, fallback, emptied, nil, view))
	}
	return errors.Join(s.move(root, manifest, profileID, stateDir, conversation), s.replace(root, fallback, emptied, nil, view))
}

// move copies the conversation into the target profile and commits the switch:
// first the manifest names the profile, then the record names the copy. A record
// that cannot follow puts the manifest back, so the two never disagree.
func (s *Sessions) move(root string, from session.Manifest, profileID, stateDir string, c session.Conversation) error {
	copied, err := launch.CopyConversation(from.Runner, c.Transcript, stateDir)
	if err != nil {
		return err
	}
	if err := setProfile(root, from.Slug, profileID); err != nil {
		return err
	}
	if err := session.RecordConversation(root, session.Conversation{ID: c.ID, Transcript: copied}); err != nil {
		return errors.Join(err, setProfile(root, from.Slug, from.Profile))
	}
	return nil
}

// conversationToMove is the recorded conversation with the transcript a switch
// copies, and false until that transcript exists.
func (s *Sessions) conversationToMove(root string, m session.Manifest) (session.Conversation, bool) {
	c, ok := session.ReadConversation(root)
	if !ok {
		return c, false
	}
	c.Transcript = s.committedTranscript(m, c)
	_, err := os.Stat(c.Transcript)
	return c, err == nil
}

// committedTranscript is the committed profile's own copy of the conversation
// when it holds one: a switch that stopped before rewriting the record leaves it
// naming the profile it left.
func (s *Sessions) committedTranscript(m session.Manifest, c session.Conversation) string {
	dir, err := s.stateDir(m.Runner, m.Profile)
	if err != nil {
		return c.Transcript
	}
	own, err := launch.TranscriptIn(m.Runner, c.Transcript, dir)
	if err != nil {
		return c.Transcript
	}
	if _, err := os.Stat(own); err != nil {
		return c.Transcript
	}
	return own
}

func setProfile(root, slug, profileID string) error {
	return session.UpdateManifest(root, func(m session.Manifest) (session.Manifest, error) {
		if m.Slug != slug {
			return m, UnknownSession(slug)
		}
		m.Profile = profileID
		return m, nil
	})
}

// stateDir is the folder the target profile keeps the runner's state in.
func (s *Sessions) stateDir(runnerID, profileID string) (string, error) {
	var profile config.RunnerProfile
	if profileID != "" {
		var ok bool
		if profile, ok = s.boot.profile(runnerID, profileID); !ok {
			return "", fmt.Errorf("%w: %q", launch.ErrProfileUnavailable, profileID)
		}
	}
	return launch.StateDir(runnerID, profile, s.boot.environ())
}

func (s *Sessions) CycleSticker(slug string) (session.Sticker, error) {
	root, err := s.validatedRoot(slug)
	if err != nil {
		return "", err
	}
	var order []session.Sticker
	if s.boot.stickers != nil {
		order = s.boot.stickers()
	}
	var sticker session.Sticker
	err = session.UpdateManifest(root, func(m session.Manifest) (session.Manifest, error) {
		if m.Slug != slug {
			return m, UnknownSession(slug)
		}
		m.Sticker = m.Sticker.Next(order)
		sticker = m.Sticker
		return m, nil
	})
	if err != nil {
		return "", err
	}
	s.Touch()
	return sticker, nil
}

func directSessionRoot(root, slug string) bool {
	clean := filepath.Clean(root)
	if filepath.Base(clean) != slug {
		return false
	}
	parent, err := filepath.EvalSymlinks(filepath.Dir(clean))
	if err != nil {
		return false
	}
	resolved, err := filepath.EvalSymlinks(clean)
	return err == nil && resolved == filepath.Join(parent, slug)
}

// Reveal shows a session's directory in the file manager. It takes no lock and
// wakes nothing: which session is on screen and what the rail draws are both
// unchanged by it.
func (s *Sessions) Reveal(client FileClient, slug string) error {
	root := s.boot.root(slug)
	if root == "" {
		return UnknownSession(slug)
	}
	return client.Reveal(root)
}

// RevealPath shows one directory inside a session in the file manager. The path
// is the client's, so it is refused unless it resolves inside the session it names.
func (s *Sessions) RevealPath(client FileClient, slug, path string) error {
	root := s.boot.root(slug)
	if root == "" {
		return UnknownSession(slug)
	}
	if _, inside := sessionpaths.Within(root, path); !inside {
		return ErrPathOutsideSession
	}
	return client.Reveal(path)
}

// CopyAsset puts one of a gallery's assets on the clipboard: an image as a
// picture, a video as a file. The client's path is refused unless it resolves
// inside the session, and the resolved target decides the kind.
func (s *Sessions) CopyAsset(client FileClient, slug, path string) error {
	root := s.boot.root(slug)
	if root == "" {
		return UnknownSession(slug)
	}
	target, err := launch.ResolveSessionFile(root, path)
	if err != nil {
		return fmt.Errorf("%w: %w", ErrPathOutsideSession, err)
	}
	media, ok := workbench.AssetMedia(target)
	if !ok {
		return ErrNotAnAsset
	}
	if media.Kind == workbench.MediaVideo {
		return client.CopyFile(target)
	}
	return client.CopyImage(target)
}

// Uncommitted names the repositories a cleanup would take changes from. It is a
// git status per repository, so it answers a click and never a poll.
func (s *Sessions) Uncommitted(slug string) ([]string, error) {
	root := s.boot.root(slug)
	if root == "" {
		return nil, UnknownSession(slug)
	}
	return s.boot.uncommitted(root)
}

// Changes lists the files a cleanup would lose, for a caller that shows them.
func (s *Sessions) Changes(ctx context.Context, slug string) (session.Changes, error) {
	root := s.boot.root(slug)
	if root == "" {
		return session.Changes{}, UnknownSession(slug)
	}
	return s.boot.changes(ctx, root)
}

// Confirmed is what the user knew when they confirmed a cleanup. The zero value
// is a caller that says nothing about it.
type Confirmed struct {
	// State is the fingerprint of the files they were shown.
	State string
	// Unchecked means they were warned that nobody could look.
	Unchecked bool
}

func (c Confirmed) silent() bool { return c.State == "" && !c.Unchecked }

// allows refuses a cleanup that would lose something they were neither shown nor
// warned about.
func (c Confirmed) allows(found session.Changes, err error) error {
	switch {
	case c.State != "" && err != nil:
		return &cleanupRefused{cleanupUnread}
	case err != nil || found.Clean() || c.State == found.State:
		return nil
	case c.State != "":
		return &cleanupRefused{cleanupChanged}
	case len(found.Repos) > 0:
		return &cleanupRefused{cleanupFound}
	}
	return nil
}

// Cleanup ends a session and removes it from disk: its worktrees and its
// directory go, and the mirrors, its branch inside them and its documents stay.
func (s *Sessions) Cleanup(slug string) error { return s.CleanupConfirmed(slug, Confirmed{}) }

// CleanupConfirmed looks again before it stops the agent, and once more after,
// because an agent can write until it stops.
func (s *Sessions) CleanupConfirmed(slug string, confirmed Confirmed) error {
	if err := settled(); err != nil {
		return err
	}
	recheck := func(root string) error {
		if confirmed.silent() {
			return nil
		}
		return confirmed.allows(s.boot.changes(context.Background(), root))
	}
	root := s.boot.root(slug)
	if root == "" {
		return UnknownSession(slug)
	}
	// Outside the lock, so a slow check holds up no other session.
	if err := recheck(root); err != nil {
		return err
	}
	s.showMu.Lock()
	defer s.showMu.Unlock()
	if root = s.boot.root(slug); root == "" {
		return UnknownSession(slug)
	}
	// Retiring first is what stops a supervisor running on an unlinked directory
	// and what stops the window recorder writing the manifest back after removal.
	state := s.BySlug(slug)
	if state != nil {
		if err := s.retireLocked(state); err != nil && !confirmed.silent() {
			return err
		}
	} else if pid, alive := session.AgentAlive(root); alive {
		return agentAlreadyRunning(filepath.Base(root), pid)
	}
	if err := recheck(root); err != nil {
		if state != nil {
			return &cleanupRefused{err.Error() + cleanupStopped}
		}
		return err
	}
	if err := s.boot.cleanup(root); err != nil {
		return err
	}
	s.dropAgentActivity(slug)
	s.Touch()
	return nil
}

// start brings up a session about to be shown, and only one, because a window
// gives a size only to the terminal it draws.
func (s *Sessions) start(root, runnerID, profileID string, resume bool) (*SessionState, error) {
	if s.retiring.Load() {
		return nil, ErrShuttingDown
	}
	if s.reopening.holds(slugFor(root)) {
		return nil, ErrReopening
	}
	// A crashed workbench leaves agent.pid behind with nothing on the other end,
	// so a dead pid boots. A live one is an error rather than a state.
	if pid, alive := session.AgentAlive(root); alive {
		return nil, agentAlreadyRunning(filepath.Base(root), pid)
	}
	// A session records the agent and profile it was assembled with, so every boot
	// after the first starts those rather than the workbench's own.
	if runnerID == "" {
		m, err := session.Load(root)
		switch {
		case err == nil:
			runnerID, profileID = m.Runner, m.Profile
		case resume || !errors.Is(err, fs.ErrNotExist):
			return nil, manifestUnreadable(sessionpaths.Manifest(root), err)
		}
	}
	socket, err := workbench.NewSocketPath()
	if err != nil {
		return nil, err
	}
	command, err := s.boot.agent(AgentRequest{
		SessionRoot: root, Socket: socket, RunnerID: runnerID, ProfileID: profileID, Resume: resume,
	})
	if err != nil {
		return nil, err
	}
	state := s.add(root, command.Argv, WithTerminalEnv(command.Env))
	state.provider = command.RunnerID
	state.profile = command.ProfileID
	control, err := s.boot.serve(state, socket)
	if err != nil {
		s.forget(state)
		return nil, err
	}
	if !state.serve(control) {
		_ = control.Close()
		s.forget(state)
		return nil, ErrNoSession
	}
	return state, nil
}

// Adopt puts a freshly assembled session on screen. The New session draft has no PTY
// to hand over, so the session boots itself here with nothing to resume.
func (s *Sessions) Adopt(root, runnerID, profileID string) error {
	return s.adopt(root, runnerID, profileID, false, nil)
}

func (s *Sessions) adopt(root, runnerID, profileID string, resume bool, view SessionView) error {
	if s.BySlug(slugFor(root)) == nil {
		if err := settled(); err != nil {
			return err
		}
	}
	s.showMu.Lock()
	defer s.showMu.Unlock()
	state := s.BySlug(slugFor(root))
	if state == nil {
		booted, err := s.start(root, runnerID, profileID, resume)
		if err != nil {
			return err
		}
		state = booted
	}
	s.present(state, view)
	return nil
}

// startHidden boots a freshly assembled session and its agent without putting
// it on screen. An agent that cannot start leaves the session unloaded.
func (s *Sessions) startHidden(root, runnerID, profileID string, run func(*SessionState) error) error {
	s.showMu.Lock()
	defer s.showMu.Unlock()
	return s.bootHidden(root, runnerID, profileID, false, run)
}

// bootHidden is called with showMu held.
func (s *Sessions) bootHidden(root, runnerID, profileID string, resume bool, run func(*SessionState) error) error {
	state := s.BySlug(slugFor(root))
	booted := state == nil
	if booted {
		var err error
		if state, err = s.start(root, runnerID, profileID, resume); err != nil {
			return err
		}
	}
	if err := run(state); err != nil {
		if booted {
			s.recycle(state)
		}
		return err
	}
	s.Touch()
	return nil
}

// recycle drops a session and puts nothing in its place. The caller reveals the
// replacement, or the fallback returned here, under the same showMu. An error means
// something may still write the conversation, so nothing may boot on it.
func (s *Sessions) recycle(state *SessionState) (fallback *SessionState, wasShown bool, err error) {
	s.boot.teardown(state)
	err = state.stop()
	fallback, wasShown = s.forget(state)
	return fallback, wasShown, err
}

// retire ends one session without ending the app.
func (s *Sessions) retire(state *SessionState) {
	s.showMu.Lock()
	defer s.showMu.Unlock()
	state.mu.Lock()
	stopped := state.stopped
	state.mu.Unlock()
	if stopped || s.BySlug(state.Slug()) != state {
		return
	}
	s.retireLocked(state)
}

// retireLocked says whether a process of the session outlived it.
func (s *Sessions) retireLocked(state *SessionState) error {
	s.boot.teardown(state)
	err := state.stop()
	_, wasShown := s.forget(state)
	s.closed(state.Slug())
	if wasShown {
		s.reveal(nil)
	} else {
		s.Touch()
	}
	return err
}

// Live names the sessions that have an agent running.
func (s *Sessions) Live() (slugs []string) {
	for _, state := range s.all() {
		if state.alive() {
			slugs = append(slugs, state.Slug())
		}
	}
	return slugs
}

func (s *Sessions) stopAll() {
	var stopping sync.WaitGroup
	for _, state := range s.all() {
		stopping.Go(func() {
			if err := state.stop(); err != nil {
				log.Printf(stopFailedLogFormat, state.Slug(), err)
			}
		})
	}
	stopping.Wait()
	s.mu.Lock()
	s.agents = map[string]*agentActivity{}
	s.mu.Unlock()
}

func (s *Sessions) add(root string, argv, env []string) *SessionState {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.seq++
	slug := slugFor(root)
	tracker := s.agents[slug]
	if tracker == nil {
		tracker = newAgentActivity(s.now)
		s.agents[slug] = tracker
	}
	state := &SessionState{
		startedAt:   time.Now(),
		terminal:    fmt.Sprintf(terminalIDFormat, s.seq),
		agents:      tracker,
		argv:        argv,
		env:         env,
		sessionSlug: slug,
		sessionRoot: root,
		scoped:      s.scoped,
		output:      newOutputStream(WindowScrollback),
	}
	s.slugs[state.Slug()] = state
	s.terms[state.terminal] = state
	return state
}

func (s *Sessions) agentActivitySnapshots() map[string]agentActivitySnapshot {
	s.mu.Lock()
	trackers := make(map[string]*agentActivity, len(s.agents))
	for slug, tracker := range s.agents {
		trackers[slug] = tracker
	}
	s.mu.Unlock()
	snapshots := make(map[string]agentActivitySnapshot, len(trackers))
	for slug, tracker := range trackers {
		snapshots[slug] = tracker.snapshot()
	}
	return snapshots
}

// agentActivitySnapshot copies one session's records and no other's.
func (s *Sessions) agentActivitySnapshot(slug string) agentActivitySnapshot {
	s.mu.Lock()
	tracker := s.agents[slug]
	s.mu.Unlock()
	if tracker == nil {
		return agentActivitySnapshot{}
	}
	return tracker.snapshot()
}

func (s *Sessions) dropAgentActivity(slug string) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.agents, slug)
}

func (s *Sessions) forget(state *SessionState) (fallback *SessionState, wasShown bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	delete(s.slugs, state.Slug())
	delete(s.terms, state.terminal)
	kept := without(s.history, state)
	s.history = kept
	if s.showing != state {
		return nil, false
	}
	s.showing = nil
	for i := len(kept) - 1; i >= 0; i-- {
		seen := kept[i]
		if s.slugs[seen.Slug()] == seen && seen.alive() {
			return seen, true
		}
	}
	return nil, true
}

// reveal puts a session on screen. A nil session is the window with none: the
// dashboard.
func (s *Sessions) reveal(state *SessionState) { s.present(state, nil) }

func (s *Sessions) present(state *SessionState, view SessionView) {
	if view == nil {
		s.markShown(state)
	} else {
		view(state)
	}
	if state != nil {
		state.agents.seen()
		if s.boot.presented != nil {
			s.boot.presented(state)
		}
	}
	s.Touch()
}

// Follow makes the session a window already shows the host's own, once that
// window starts following the host. shown answers false when none does.
func (s *Sessions) Follow(shown func() (string, bool)) {
	s.showMu.Lock()
	defer s.showMu.Unlock()
	if slug, ok := shown(); ok {
		s.markShown(s.BySlug(slug))
		s.Touch()
	}
}

func (s *Sessions) markShown(state *SessionState) {
	s.mu.Lock()
	if s.showing != state {
		s.showing = state
		if state != nil {
			s.history = append(without(s.history, state), state)
		}
	}
	s.mu.Unlock()
	if s.boot.shown != nil {
		s.boot.shown(state)
	}
}

func (s *Sessions) Current() *SessionState {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.showing
}

func (s *Sessions) BySlug(slug string) *SessionState {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.slugs[slug]
}

func (s *Sessions) ByTerminal(id string) (*SessionState, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	state, ok := s.terms[id]
	return state, ok
}

func (s *Sessions) all() []*SessionState {
	s.mu.Lock()
	defer s.mu.Unlock()
	out := make([]*SessionState, 0, len(s.terms))
	for _, state := range s.terms {
		out = append(out, state)
	}
	return out
}

func (s *Sessions) Placing() bool { return s.placementShown.Load() }

func (s *Sessions) SetPlacing(shown bool) {
	s.placementShown.Store(shown)
	s.Touch()
}

func (s *Sessions) Touch() {
	select {
	case s.touched <- struct{}{}:
	default:
	}
}

func (s *Sessions) RepositoriesChanged(root string) { s.changed(&s.repoChanges, root) }

func (s *Sessions) takeRepositoryChanges() []string { return s.take(&s.repoChanges) }

// pullRequestsChanged marks a session's pull requests stale without touching its repo measurements.
func (s *Sessions) pullRequestsChanged(root string) { s.changed(&s.pullChanges, root) }

func (s *Sessions) takePullRequestChanges() []string { return s.take(&s.pullChanges) }

func (s *Sessions) changed(set *map[string]struct{}, root string) {
	s.mu.Lock()
	(*set)[root] = struct{}{}
	s.mu.Unlock()
	s.Touch()
}

// QueuePicker records an agent escalation on the session it names and raises
// nothing. The picker opens when the user next arrives there, so a request they
// never arrive at expires unseen rather than taking the screen.
func (s *Sessions) QueuePicker(req workbench.PickerRequest) error {
	slug := slugFor(req.SessionRoot)
	state := s.BySlug(slug)
	if state == nil {
		return UnknownSession(slug)
	}
	state.RequestPicker(req)
	s.Touch()
	return nil
}

func (s *Sessions) take(set *map[string]struct{}) []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	roots := make([]string, 0, len(*set))
	for root := range *set {
		roots = append(roots, root)
	}
	*set = map[string]struct{}{}
	return roots
}

// without is history with one session removed, filtered in place.
func without(history []*SessionState, state *SessionState) []*SessionState {
	kept := history[:0]
	for _, seen := range history {
		if seen != state {
			kept = append(kept, seen)
		}
	}
	clear(history[len(kept):])
	return kept
}

// Rail is the order that the user keeps the sessions in, for the next daemon.
func (s *Sessions) Rail() []string {
	s.mu.Lock()
	defer s.mu.Unlock()
	return slices.Clone(s.rail)
}

// SetRail takes up the order that the daemon before this one kept.
func (s *Sessions) SetRail(slugs []string) {
	s.mu.Lock()
	s.rail = slices.Clone(slugs)
	s.mu.Unlock()
	s.Touch()
}

// railOrder preserves user moves and prepends newly discovered sessions.
func (s *Sessions) railOrder(rows []status.SessionRow) []status.SessionRow {
	found := make(map[string]status.SessionRow, len(rows))
	for _, row := range rows {
		found[row.Slug] = row
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	placed := make(map[string]bool, len(s.rail))
	for _, slug := range s.rail {
		placed[slug] = true
	}
	// rows arrive most recent first, so prepending the batch whole keeps them in
	// that order rather than reversing it.
	var fresh []string
	for _, row := range rows {
		if !placed[row.Slug] {
			placed[row.Slug] = true
			fresh = append(fresh, row.Slug)
		}
	}
	if len(fresh) > 0 {
		s.rail = append(fresh, s.rail...)
	}
	out := make([]status.SessionRow, 0, len(rows))
	for _, slug := range s.rail {
		// A session gone from disk keeps its place in the sequence, so it
		// returns to the same position rather than landing at the end.
		if row, ok := found[slug]; ok {
			out = append(out, row)
		}
	}
	return out
}

// slugFor is a session's key: the name of its directory.
func slugFor(root string) string {
	if root == "" {
		return ""
	}
	return filepath.Base(root)
}
