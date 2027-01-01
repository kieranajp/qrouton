package mcpserver

import (
	"context"
	"fmt"
	"path"
	"path/filepath"
	"regexp"
	"slices"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/google/shlex"
	"github.com/kieranajp/qrouton/internal/kinds"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// escalatePollInterval and escalateTimeout govern awaitEscalation; they are
// vars so tests can shrink them instead of waiting out the real ceiling.
var (
	escalateTimeout      = 30 * time.Minute
	escalatePollInterval = 2 * time.Second
	viewportWaitTimeout  = 750 * time.Millisecond
	viewportPollInterval = 25 * time.Millisecond
)

// windowManager owns qrouton's slice of the workbench: the editor window plus
// whatever the agent opens. Its registry maps a logical name the agent chooses
// to the workbench's own window id, and reusing a name replaces the window.
type windowManager struct {
	root    string
	editor  launch.EditorCommand
	host    workbench.WindowHost
	mu      sync.Mutex
	claims  uint64
	windows map[string]windowEntry
}

// windowEntry is a registered window, or — while id is empty — an open still in
// flight. claim orders opens racing on one name.
type windowEntry struct {
	id    string
	claim uint64
}

func newWindowManager(root string, editor launch.EditorCommand, host workbench.WindowHost) *windowManager {
	return &windowManager{root: root, editor: editor, host: host, windows: map[string]windowEntry{}}
}

// open replaces any window registered under name with a fresh one, running the
// host round trips off m.mu so one slow open cannot stall every other window
// tool. Opens racing on one name resolve to the later claim; the loser's window
// is closed rather than left behind.
func (m *windowManager) open(ctx context.Context, name string, opts workbench.WindowOptions) (string, error) {
	previous, claim := m.claim(name)
	if previous != "" {
		_ = m.host.Close(ctx, previous)
	}
	id, err := m.host.Open(ctx, opts)
	if err != nil {
		m.release(name, claim)
		return "", err
	}
	if !m.commit(name, claim, id) {
		_ = m.host.Close(ctx, id)
	}
	return id, nil
}

func (m *windowManager) claim(name string) (previous string, claim uint64) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.claims++
	displaced := m.windows[name]
	m.windows[name] = windowEntry{claim: m.claims}
	return displaced.id, m.claims
}

// commit registers an opened window, reporting false if a later claim on the
// same name has already overtaken it.
func (m *windowManager) commit(name string, claim uint64, id string) bool {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.windows[name].claim != claim {
		return false
	}
	m.windows[name] = windowEntry{id: id, claim: claim}
	return true
}

func (m *windowManager) release(name string, claim uint64) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if entry, ok := m.windows[name]; ok && entry.claim == claim {
		delete(m.windows, name)
	}
}

func (m *windowManager) openFile(ctx context.Context, input openFileInput) (string, *workbench.DocumentViewport, error) {
	span := workbench.LineSpan{Line: input.Line, Through: input.Through}
	opts, err := launch.DocumentWindow(m.root, input.Path, m.editor, span)
	if err != nil {
		return "", nil, err
	}
	opts.Select = resolveForeground(input.Foreground, thoughtsSource(opts.Source))
	id, err := m.open(ctx, editorWindowName, opts)
	if err != nil {
		return "", nil, fmt.Errorf("open file window: %w", err)
	}
	first, last, focused := opts.Span.Bounds()
	if opts.Kind == workbench.KindDocument {
		viewport, err := m.openedViewport(ctx, id, opts.Source, opts.Select)
		if err != nil {
			return "", nil, fmt.Errorf("read opened file viewport: %w", err)
		}
		message := fmt.Sprintf(renderedSpanUnverifiedFormat, opts.Source, lineRange(first, last), viewportSummary(viewport))
		if !focused {
			message = fmt.Sprintf(renderedFileFormat, opts.Source, viewportSummary(viewport))
		} else if intersects(viewport, first, last) {
			message = fmt.Sprintf(renderedSpanVisibleFormat, opts.Source, lineRange(first, last), viewportSummary(viewport))
		}
		return message + auditProblems(opts), viewport, nil
	}
	line, _, ok := span.Bounds()
	if !ok {
		line = 1
	}
	return fmt.Sprintf(openedFileFormat, opts.Source, line), nil, nil
}

func auditProblems(opts workbench.WindowOptions) string {
	if status.DocumentKind(opts.Source) != kinds.Audit.Label() {
		return ""
	}
	problems := status.ReadAudit(opts.Content).Problems
	if len(problems) == 0 {
		return ""
	}
	return fmt.Sprintf(auditProblemsFormat, strings.Join(problems, auditProblemJoiner))
}

func resolveForeground(foreground *bool, defaultSelect bool) bool {
	if foreground != nil {
		return *foreground
	}
	return defaultSelect
}

func (m *windowManager) openAssets(ctx context.Context, input openAssetsInput) (string, error) {
	refs, err := launch.AssetReferences(m.root, input.Paths)
	if err != nil {
		return "", err
	}
	name := strings.TrimSpace(input.Name)
	if name == "" {
		name = defaultAssetsWindowName
	}
	if name == editorWindowName {
		return "", ErrReservedWindowName
	}
	if _, err := m.open(ctx, name, workbench.WindowOptions{
		Kind: workbench.KindDocument, Label: name, Format: workbench.FormatAssets,
		Assets: refs, Select: resolveForeground(input.Foreground, false),
	}); err != nil {
		return "", fmt.Errorf("open asset gallery: %w", err)
	}
	return fmt.Sprintf(openedAssetsFormat, len(refs), name, len(refs)) + looseAssets(refs), nil
}

func looseAssets(refs []workbench.AssetRef) string {
	var loose []string
	for _, ref := range refs {
		folder, name := path.Split(ref.Source)
		if folder == sessionpaths.AssetsFolder+"/" && !slices.Contains(loose, name) {
			loose = append(loose, name)
		}
	}
	if len(loose) == 0 {
		return ""
	}
	return fmt.Sprintf(looseAssetsFormat, strings.Join(loose, looseAssetJoiner))
}

func thoughtsSource(source string) bool {
	clean := filepath.Clean(source)
	if filepath.IsAbs(clean) {
		return false
	}
	parts := strings.Split(clean, string(filepath.Separator))
	return len(parts) > 1 && parts[0] == sessionpaths.ThoughtsDirName
}

func (m *windowManager) openedViewport(ctx context.Context, id, source string, selected bool) (*workbench.DocumentViewport, error) {
	if selected {
		return m.awaitViewport(ctx, id, source)
	}
	viewport, err := m.host.Viewport(ctx, id)
	if err != nil {
		return nil, err
	}
	if viewport == nil {
		return workbench.UnmeasuredViewport(source), nil
	}
	unread := *viewport
	unread.Available = false
	unread.Selected = false
	unread.Intervals = workbench.NoIntervals()
	return &unread, nil
}

func (m *windowManager) awaitViewport(ctx context.Context, id, source string) (*workbench.DocumentViewport, error) {
	last := workbench.UnmeasuredViewport(source)
	deadline := time.NewTimer(viewportWaitTimeout)
	defer deadline.Stop()
	ticker := time.NewTicker(viewportPollInterval)
	defer ticker.Stop()
	for {
		viewport, err := m.host.Viewport(ctx, id)
		if err != nil {
			return nil, err
		}
		if viewport != nil {
			last = viewport.Measured()
			if viewport.Selected && viewport.Available {
				return viewport, nil
			}
		}
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-deadline.C:
			return last, nil
		case <-ticker.C:
		}
	}
}

func intersects(viewport *workbench.DocumentViewport, first, last int) bool {
	if viewport == nil || !viewport.Available || !viewport.Selected {
		return false
	}
	for _, interval := range viewport.Intervals {
		if interval.Line <= last && interval.To >= first {
			return true
		}
	}
	return false
}

func lineRange(first, last int) string {
	if first == last {
		return fmt.Sprintf(singleLineFormat, first)
	}
	return fmt.Sprintf(lineRangeFormat, first, last)
}

func (m *windowManager) run(ctx context.Context, input runCommandInput) (string, error) {
	if strings.TrimSpace(input.Command) == "" {
		return "", ErrCommandRequired
	}
	name := strings.TrimSpace(input.Name)
	if name == "" {
		name = defaultCommandWindowName
	}
	if name == editorWindowName {
		return "", ErrReservedWindowName
	}
	cwd := m.root
	if trimmed := strings.TrimSpace(input.Cwd); trimmed != "" {
		dir, err := launch.ResolveSessionDir(m.root, trimmed)
		if err != nil {
			return "", err
		}
		cwd = dir
	}
	if _, err := m.open(ctx, name, workbench.WindowOptions{
		Kind:        workbench.KindTerminal,
		Label:       name,
		Icon:        workbench.IconCommand,
		Cwd:         cwd,
		Command:     []string{shellBin, shellLoginFlag, input.Command},
		CommandName: commandName(name, input.Command),
		Select:      resolveForeground(input.Foreground, false),
	}); err != nil {
		return "", fmt.Errorf("run command: %w", err)
	}
	where := sessionRootScope
	if rel, err := filepath.Rel(m.root, cwd); err == nil && rel != currentDir {
		where = rel
	}
	return fmt.Sprintf(runningFormat, name, where, name, name), nil
}

var (
	executableName = regexp.MustCompile(`^[a-zA-Z0-9_][a-zA-Z0-9_.+-]{0,39}$`)
	assignment     = regexp.MustCompile(`^[a-zA-Z_][a-zA-Z0-9_]*=`)
)

func commandName(label, command string) string {
	if !strings.EqualFold(label, defaultCommandWindowName) {
		return ""
	}
	words, err := shlex.Split(command)
	if err != nil {
		return ""
	}
	for i, word := range words {
		if strings.ContainsAny(word, "`(){};|&<>") {
			return ""
		}
		if assignment.MatchString(word) {
			continue
		}
		if strings.HasPrefix(word, "-") || strings.ContainsAny(word, "=$: \t\r\n") {
			return ""
		}
		bin := filepath.Base(word)
		switch bin {
		case "env", "exec", "command":
			continue
		case "sh", "bash", "zsh", "dash", "fish", "ksh":
			return ""
		}
		if !executableName.MatchString(bin) {
			return ""
		}
		// Only known subcommands are safe to show alongside the executable.
		if i+1 < len(words) {
			switch sub := bin + " " + words[i+1]; sub {
			case "go test", "go run", "go build", "go vet", "cargo test", "cargo build", "cargo run", "cargo check", "cargo clippy",
				"npm run", "npm test", "pnpm run", "pnpm test", "yarn test", "git status", "git diff", "make test", "make check":
				return sub
			}
		}
		return bin
	}
	return ""
}

func (m *windowManager) read(ctx context.Context, input readWindowInput) (readWindowResult, error) {
	name := strings.TrimSpace(input.Name)
	id, err := m.liveWindow(ctx, name)
	if err != nil {
		return readWindowResult{}, err
	}
	read, err := m.host.Read(ctx, id, input.Full)
	if err != nil {
		return readWindowResult{}, fmt.Errorf("read window %q: %w", name, err)
	}
	text := strings.TrimRight(read.Text, "\n")
	if strings.TrimSpace(text) == "" {
		text = fmt.Sprintf(noOutputFormat, name)
	}
	if len(text) > readWindowLimit {
		text = truncatedPrefix + text[len(text)-readWindowLimit:]
	}
	result := readWindowResult{Output: text, Terminal: read.Terminal}
	if read.Terminal != nil {
		return result, nil
	}
	viewport, err := m.host.Viewport(ctx, id)
	if err != nil {
		result.Output += "\n\n" + viewportMeasurementUnavailable
		return result, nil
	}
	if viewport.Measured() != nil {
		result.Output += "\n\n" + viewportSummary(viewport)
	}
	result.Viewport = viewport
	return result, nil
}

func viewportSummary(viewport *workbench.DocumentViewport) string {
	if viewport == nil || !viewport.Selected {
		return viewportUnavailableUnselected
	}
	if !viewport.Available {
		return viewportUnavailableSelected
	}
	if len(viewport.Intervals) == 0 {
		return viewportMeasuredEmpty
	}
	ranges := make([]string, 0, len(viewport.Intervals))
	for _, interval := range viewport.Intervals {
		ranges = append(ranges, lineRange(interval.Line, interval.To))
	}
	return fmt.Sprintf(viewportMeasuredFormat, strings.Join(ranges, viewportRangeJoiner))
}

func (m *windowManager) closeWindow(ctx context.Context, input windowNameInput) (string, error) {
	name := strings.TrimSpace(input.Name)
	id, err := m.liveWindow(ctx, name)
	if err != nil {
		return "", err
	}
	m.forget(name, id)
	_ = m.host.Close(ctx, id)
	return fmt.Sprintf(closedFormat, name), nil
}

// liveWindow prunes registry entries for windows closed outside the manager.
func (m *windowManager) liveWindow(ctx context.Context, name string) (string, error) {
	m.mu.Lock()
	entry := m.windows[name]
	m.mu.Unlock()
	if entry.id == "" {
		return "", noSuchWindow(name)
	}
	// A failing check is not evidence of absence: keep the window and let the
	// caller's own action report whatever is actually wrong.
	if live, err := m.host.Exists(ctx, entry.id); err == nil && !live {
		m.forget(name, entry.id)
		return "", windowGone(name)
	}
	return entry.id, nil
}

func (m *windowManager) forget(name, id string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if current, exists := m.windows[name]; exists && current.id == id {
		delete(m.windows, name)
	}
}

func (m *windowManager) showDiff(ctx context.Context, input showDiffInput) (string, error) {
	req, err := newDiffRequest(input)
	if err != nil {
		return "", err
	}
	scope, label := allReposScope, diffWindowName
	var result diffResult
	if repo := strings.TrimSpace(input.Repo); repo != "" {
		dir, err := launch.ResolveSessionDir(m.root, repo)
		if err != nil {
			return "", err
		}
		scope, label = repo, diffWindowName+diffWindowSeparator+filepath.Base(dir)
		result = req.run(ctx, oneRepo(m.root, dir, repo), false)
	} else {
		result = req.run(ctx, sessionRepos(ctx, m.root), true)
	}
	text := result.text
	if strings.TrimSpace(text) == "" {
		text = fmt.Sprintf(emptyDiffFormat, scope)
	}
	if _, err := m.open(ctx, label, workbench.WindowOptions{
		Kind:    workbench.KindDocument,
		Label:   label,
		Icon:    workbench.IconDocument,
		Content: text,
		Format:  workbench.FormatDiff,
		Select:  resolveForeground(input.Foreground, false),
	}); err != nil {
		return "", fmt.Errorf("show diff: %w", err)
	}
	return strings.TrimSpace(fmt.Sprintf(showingDiffFormat, scope, label, compared(result.notes))), nil
}

func (m *windowManager) notify(ctx context.Context, input notifyInput) (string, error) {
	message := strings.TrimSpace(input.Message)
	if message == "" {
		return "", ErrMessageRequired
	}
	if _, err := m.open(ctx, notifyWindowName, workbench.WindowOptions{
		Kind:      workbench.KindDocument,
		Label:     notifyWindowLabel,
		Content:   message,
		Attention: true,
		Select:    resolveForeground(input.Foreground, false),
	}); err != nil {
		return "", fmt.Errorf("notify: %w", err)
	}
	return fmt.Sprintf(notifiedFormat, message), nil
}

// escalate gives focus to a pre-filled picker and waits for a newer outcome.
// Confirmation survives the race between polling and the supervisor replacing this process.
func (m *windowManager) escalate(ctx context.Context, input escalateInput) (string, error) {
	name := strings.TrimSpace(input.Name)
	if name == "" {
		return "", ErrNameRequired
	}
	spawnedAt := time.Now()
	if err := m.host.Picker(ctx, workbench.PickerRequest{
		SessionRoot: m.root,
		Name:        name,
		Prefix:      strings.TrimSpace(input.BranchPrefix),
		Deadline:    spawnedAt.Add(escalateTimeout),
	}); err != nil {
		return "", fmt.Errorf("escalate: %w", err)
	}
	return awaitEscalation(ctx, m.root, spawnedAt)
}

// awaitEscalation polls the manifest for an escalation outcome newer than
// spawnedAt, without holding m.mu — a blocking poll must not stall every other
// MCP tool the agent might call while the picker is open.
func awaitEscalation(ctx context.Context, root string, spawnedAt time.Time) (string, error) {
	ticker := time.NewTicker(escalatePollInterval)
	defer ticker.Stop()
	timeout := time.NewTimer(escalateTimeout)
	defer timeout.Stop()
	for {
		if message, done := escalationOutcome(root, spawnedAt); done {
			return message, nil
		}
		select {
		case <-ctx.Done():
			return "", ctx.Err()
		case <-timeout.C:
			return escalationTimeoutMessage, nil
		case <-ticker.C:
		}
	}
}

func escalationOutcome(root string, spawnedAt time.Time) (string, bool) {
	m, err := session.Load(root)
	if err != nil || m.Escalation == nil || !m.Escalation.At.After(spawnedAt) {
		return "", false
	}
	if m.Escalation.Status == session.EscalationCancelled {
		return escalationCancelledMessage, true
	}
	return escalationConfirmedMessage, true
}

// list names the windows still open, dropping any the user has closed. An
// unreadable window list is not evidence of absence, and neither is a window
// opened after that list was taken, so both stand.
func (m *windowManager) list(ctx context.Context) []string {
	m.mu.Lock()
	asked := make(map[string]bool, len(m.windows))
	for _, entry := range m.windows {
		asked[entry.id] = true
	}
	m.mu.Unlock()

	live, err := m.host.List(ctx)
	open := make(map[string]bool, len(live))
	for _, id := range live {
		open[id] = true
	}

	m.mu.Lock()
	defer m.mu.Unlock()
	names := make([]string, 0, len(m.windows))
	for name, entry := range m.windows {
		if entry.id == "" {
			continue
		}
		if err != nil || open[entry.id] || !asked[entry.id] {
			names = append(names, name)
			continue
		}
		delete(m.windows, name)
	}
	sort.Strings(names)
	return names
}

func (m *windowManager) focusAsset(ctx context.Context, input focusAssetInput) (string, error) {
	name := strings.TrimSpace(input.Name)
	if name == "" {
		return "", ErrNameRequired
	}
	id, err := m.liveWindow(ctx, name)
	if err != nil {
		return "", err
	}
	selected, err := m.host.FocusAsset(ctx, id, input.Index)
	if err != nil {
		return "", fmt.Errorf(focusAssetErrorFormat, name, err)
	}
	return fmt.Sprintf(focusedAssetFormat, selected.CurrentIndex, selected.Count, name), nil
}
