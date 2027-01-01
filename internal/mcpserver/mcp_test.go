package mcpserver

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/gittest"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/modelcontextprotocol/go-sdk/mcp"
)

var testEditor = launch.EditorCommand{Argv: []string{"vi", "+{line}", "{path}"}, Template: true}

type readCall struct {
	id   string
	full bool
}

// fakeHost stands in for the desktop process: it records what the window
// manager asked of it, and lets a test script the answers, failures included.
type fakeHost struct {
	focuses []struct {
		id    string
		index int
	}
	focusErr error
	mu       sync.Mutex

	opens  []workbench.WindowOptions
	ids    []string
	closes []string
	reads  []readCall
	views  []string
	checks []string
	lists  int

	live map[string]bool

	pickers   []workbench.PickerRequest
	pickerErr error

	terminal    *workbench.TerminalState
	text        string
	readErr     error
	viewports   []*workbench.DocumentViewport
	viewportErr error
	existsErr   error
	listIDs     []string
	listErr     error
	openErr     error

	focusEntered chan struct{}
	focusGate    chan struct{}
	openEntered  chan struct{}
	openGate     chan struct{}
}

// blockOpen holds the next Open until release is called, without holding the
// fake's own lock, so the rest of the host stays answerable meanwhile.
func (h *fakeHost) blockOpen() (entered <-chan struct{}, release func()) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.openEntered, h.openGate = make(chan struct{}), make(chan struct{})
	gate := h.openGate
	return h.openEntered, sync.OnceFunc(func() { close(gate) })
}

func (h *fakeHost) Open(_ context.Context, opts workbench.WindowOptions) (string, error) {
	h.mu.Lock()
	entered, gate := h.openEntered, h.openGate
	h.openEntered, h.openGate = nil, nil
	h.mu.Unlock()
	if gate != nil {
		close(entered)
		<-gate
	}

	h.mu.Lock()
	defer h.mu.Unlock()
	if h.openErr != nil {
		return "", h.openErr
	}
	id := fmt.Sprintf("window-%d", len(h.opens)+1)
	h.opens = append(h.opens, opts)
	h.ids = append(h.ids, id)
	if h.live == nil {
		h.live = map[string]bool{}
	}
	h.live[id] = true
	return id, nil
}

func (h *fakeHost) Close(_ context.Context, id string) error {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.closes = append(h.closes, id)
	delete(h.live, id)
	return nil
}

func (h *fakeHost) Read(_ context.Context, id string, full bool) (workbench.WindowRead, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.reads = append(h.reads, readCall{id: id, full: full})
	return workbench.WindowRead{Text: h.text, Terminal: h.terminal}, h.readErr
}

func (h *fakeHost) Viewport(_ context.Context, id string) (*workbench.DocumentViewport, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.views = append(h.views, id)
	if h.viewportErr != nil {
		return nil, h.viewportErr
	}
	if len(h.viewports) == 0 {
		return nil, nil
	}
	viewport := h.viewports[0]
	if len(h.viewports) > 1 {
		h.viewports = h.viewports[1:]
	}
	return viewport, nil
}

func (h *fakeHost) Exists(_ context.Context, id string) (bool, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.checks = append(h.checks, id)
	if h.existsErr != nil {
		return false, h.existsErr
	}
	return h.live[id], nil
}

func (h *fakeHost) List(_ context.Context) ([]string, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.lists++
	if h.listErr != nil {
		return nil, h.listErr
	}
	if h.listIDs != nil {
		return slices.Clone(h.listIDs), nil
	}
	ids := make([]string, 0, len(h.live))
	for id := range h.live {
		ids = append(ids, id)
	}
	slices.Sort(ids)
	return ids, nil
}

func (h *fakeHost) Adopt(context.Context, string, bool) error { return nil }

func (h *fakeHost) Picker(_ context.Context, req workbench.PickerRequest) error {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.pickers = append(h.pickers, req)
	return h.pickerErr
}

// drop takes a window away behind the manager's back, the way a user closing a
// window by hand does.
func (h *fakeHost) drop(id string) {
	h.mu.Lock()
	defer h.mu.Unlock()
	delete(h.live, id)
}

func newTestManager(t *testing.T) (*windowManager, *fakeHost, string) {
	t.Helper()
	dir := t.TempDir()
	host := &fakeHost{}
	return newWindowManager(dir, testEditor, host), host, dir
}

func TestOpenAssetsPreservesOrderNamesAndSelection(t *testing.T) {
	m, host, root := newTestManager(t)
	for _, name := range []string{"z.PNG", "a.webp"} {
		if err := os.WriteFile(filepath.Join(root, name), []byte("asset"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	message, err := m.openAssets(context.Background(), openAssetsInput{Paths: []string{"z.PNG", "a.webp", "z.PNG"}})
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(message, "assets") || !strings.Contains(message, "1") {
		t.Fatalf("message = %q", message)
	}
	got := host.opens[0]
	if got.Format != workbench.FormatAssets || got.Source != "" || got.Select || len(got.Assets) != 3 || got.Assets[2].Source != "z.PNG" {
		t.Fatalf("options = %+v", got)
	}
	if _, err := m.openAssets(context.Background(), openAssetsInput{Paths: []string{"a.webp"}, Name: " Compare ", Foreground: boolPtr(true)}); err != nil {
		t.Fatal(err)
	}
	if !host.opens[1].Select {
		t.Fatal("foreground gallery was not selected")
	}
	if names := m.list(context.Background()); !slices.Equal(names, []string{"Compare", "assets"}) {
		t.Fatalf("names = %v", names)
	}
	if _, err := m.openAssets(context.Background(), openAssetsInput{Paths: []string{"a.webp"}, Name: editorWindowName}); !errors.Is(err, ErrReservedWindowName) {
		t.Fatalf("reserved = %v", err)
	}
}

// Catches a loose file refused or opened without a word, and a filed one drawing the warning.
func TestOpenAssetsWarnsAboutFilesLooseInTheAssetsFolder(t *testing.T) {
	m, host, root := newTestManager(t)
	if err := os.Symlink(t.TempDir(), filepath.Join(root, "thoughts")); err != nil {
		t.Fatal(err)
	}
	assets := filepath.Join(root, "thoughts", "assets")
	if err := os.MkdirAll(filepath.Join(assets, "retry"), 0o755); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"loose.png", "retry/filed.png"} {
		if err := os.WriteFile(filepath.Join(assets, name), []byte("asset"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	for _, tc := range []struct {
		path string
		warn bool
	}{
		{"thoughts/assets/loose.png", true},
		{filepath.Join(assets, "loose.png"), true},
		{"thoughts/assets/retry/../loose.png", true},
		{"thoughts/assets/retry/filed.png", false},
	} {
		message, err := m.openAssets(context.Background(), openAssetsInput{Paths: []string{tc.path, "thoughts/assets/retry/filed.png"}})
		if err != nil {
			t.Fatal(err)
		}
		if warned := strings.Contains(message, "directly in thoughts/assets/: loose.png."); warned != tc.warn {
			t.Errorf("%s: %q", tc.path, message)
		}
	}
	if len(host.opens) != 4 {
		t.Fatalf("opened %d galleries, want 4", len(host.opens))
	}
}

func TestOpenAssetsValidatesBeforeReplacingAndReadHasNoViewport(t *testing.T) {
	m, host, root := newTestManager(t)
	if err := os.WriteFile(filepath.Join(root, "one.png"), []byte("asset"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := m.openAssets(context.Background(), openAssetsInput{Paths: []string{"one.png"}, Name: "gallery"}); err != nil {
		t.Fatal(err)
	}
	if _, err := m.openAssets(context.Background(), openAssetsInput{Paths: []string{"missing.png"}, Name: "gallery"}); err == nil {
		t.Fatal("accepted missing asset")
	}
	if len(host.closes) != 0 {
		t.Fatalf("invalid replacement closed %v", host.closes)
	}
	host.text = strings.Repeat("1. one.png\n", readWindowLimit+1) + "Current asset: 1 of 1"
	result, err := m.read(context.Background(), readWindowInput{Name: "gallery"})
	text, viewport := result.Output, result.Viewport
	if err != nil || viewport != nil || !strings.HasSuffix(text, "Current asset: 1 of 1") {
		t.Fatalf("read = %q, %+v, %v", text, viewport, err)
	}
}

func TestOpenAssetsMCPResponseHasMessageAndNoViewport(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "one.png"), []byte("asset"), 0o644); err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	server := newMCPServer(root, testEditor, &fakeHost{}, session.ModeRPI)
	client := mcp.NewClient(&mcp.Implementation{Name: "test", Version: "1"}, nil)
	serverTransport, clientTransport := mcp.NewInMemoryTransports()
	ss, err := server.Connect(ctx, serverTransport, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer ss.Close()
	cs, err := client.Connect(ctx, clientTransport, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()
	result, err := cs.CallTool(ctx, &mcp.CallToolParams{Name: toolOpenAssets, Arguments: openAssetsInput{Paths: []string{"one.png"}}})
	if err != nil || result.IsError {
		t.Fatalf("result = %+v, %v", result, err)
	}
	for _, args := range []map[string]any{
		{"name": "assets", "index": 0}, {"name": "assets", "index": -1}, {"name": "assets", "index": 2},
		{"name": "assets", "index": 1.5}, {"name": "assets", "index": 1e50}, {"index": 1}, {"name": "assets"}, {"name": " ", "index": 1},
	} {
		failed, callErr := cs.CallTool(ctx, &mcp.CallToolParams{Name: toolFocusAsset, Arguments: args})
		if callErr == nil && !failed.IsError {
			t.Fatalf("accepted focus arguments %+v", args)
		}
	}
	focused, callErr := cs.CallTool(ctx, &mcp.CallToolParams{Name: toolFocusAsset, Arguments: map[string]any{"name": "assets", "index": 1}})
	if callErr != nil || focused.IsError {
		t.Fatalf("focus = %+v, %v", focused, callErr)
	}
	output := structuredOutput(t, result.StructuredContent)
	if _, ok := output[keyMessage].(string); !ok {
		t.Fatalf("output = %#v", output)
	}
	if _, ok := output["viewport"]; ok {
		t.Fatalf("asset response has viewport: %#v", output)
	}
}

// A ceiling these tests never mean to reach: they end when the poll sees the
// stanza, and a loaded runner stalls for longer than the wait they are timing.
const escalateCeiling = 10 * time.Second

// shortEscalatePoll shrinks escalate's poll interval and timeout for the
// duration of a test, restoring them on cleanup.
func shortEscalatePoll(t *testing.T, timeout time.Duration) {
	t.Helper()
	originalTimeout, originalInterval := escalateTimeout, escalatePollInterval
	escalateTimeout, escalatePollInterval = timeout, 5*time.Millisecond
	t.Cleanup(func() { escalateTimeout, escalatePollInterval = originalTimeout, originalInterval })
}

func shortViewportPoll(t *testing.T, timeout time.Duration) {
	t.Helper()
	originalTimeout, originalInterval := viewportWaitTimeout, viewportPollInterval
	viewportWaitTimeout, viewportPollInterval = timeout, time.Millisecond
	t.Cleanup(func() { viewportWaitTimeout, viewportPollInterval = originalTimeout, originalInterval })
}

func boolPtr(value bool) *bool { return &value }

func TestForegroundResolvesEveryOpeningTool(t *testing.T) {
	for _, tc := range []struct {
		name       string
		foreground *bool
		want       bool
	}{
		{"omitted", nil, false},
		{"false", boolPtr(false), false},
		{"true", boolPtr(true), true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Run("open file", func(t *testing.T) {
				m, host, dir := newTestManager(t)
				if err := os.WriteFile(filepath.Join(dir, "main.go"), []byte("package main\n"), 0o644); err != nil {
					t.Fatal(err)
				}
				if _, _, err := m.openFile(context.Background(), openFileInput{Path: "main.go", Foreground: tc.foreground}); err != nil {
					t.Fatal(err)
				}
				if got := host.opens[0].Select; got != tc.want {
					t.Fatalf("Select = %v, want %v", got, tc.want)
				}
			})
			t.Run("run command", func(t *testing.T) {
				m, host, _ := newTestManager(t)
				if _, err := m.run(context.Background(), runCommandInput{Command: "serve", Foreground: tc.foreground}); err != nil {
					t.Fatal(err)
				}
				if got := host.opens[0].Select; got != tc.want {
					t.Fatalf("Select = %v, want %v", got, tc.want)
				}
			})
			t.Run("show diff", func(t *testing.T) {
				m, host, _ := newTestManager(t)
				if _, err := m.showDiff(context.Background(), showDiffInput{Foreground: tc.foreground}); err != nil {
					t.Fatal(err)
				}
				if got := host.opens[0].Select; got != tc.want {
					t.Fatalf("Select = %v, want %v", got, tc.want)
				}
			})
			t.Run("notify", func(t *testing.T) {
				m, host, _ := newTestManager(t)
				if _, err := m.notify(context.Background(), notifyInput{Message: "done", Foreground: tc.foreground}); err != nil {
					t.Fatal(err)
				}
				if got := host.opens[0].Select; got != tc.want {
					t.Fatalf("Select = %v, want %v", got, tc.want)
				}
			})
		})
	}
}

func TestOpenFileForegroundDefaultsToCanonicalThoughtsSource(t *testing.T) {
	m, host, root := newTestManager(t)
	parked := filepath.Join(t.TempDir(), "parked")
	if err := os.MkdirAll(filepath.Join(parked, "shared"), 0o755); err != nil {
		t.Fatal(err)
	}
	thought := filepath.Join(parked, "shared", "P007.md")
	if err := os.WriteFile(thought, []byte("# Plan\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(parked, sessionpaths.ThoughtsLink(root)); err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Join(root, "thoughts-old"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, "thoughts-old", "P008.md"), []byte("# Not thoughts\n"), 0o644); err != nil {
		t.Fatal(err)
	}

	for _, tc := range []struct {
		name       string
		path       string
		foreground *bool
		want       bool
	}{
		{"thoughts relative", filepath.Join("thoughts", "shared", "P007.md"), nil, true},
		{"thoughts explicit background", filepath.Join("thoughts", "shared", "P007.md"), boolPtr(false), false},
		{"thoughts absolute", thought, nil, true},
		{"thoughts lookalike", filepath.Join("thoughts-old", "P008.md"), nil, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if _, _, err := m.openFile(context.Background(), openFileInput{Path: tc.path, Foreground: tc.foreground}); err != nil {
				t.Fatal(err)
			}
			got := host.opens[len(host.opens)-1]
			if got.Select != tc.want {
				t.Fatalf("Select = %v, want %v", got.Select, tc.want)
			}
			if tc.want && got.Source != filepath.Join("thoughts", "shared", "P007.md") {
				t.Fatalf("Source = %q, want canonical thoughts source", got.Source)
			}
		})
	}
}

func TestBackgroundMarkdownOpenReadsOneUnselectedViewport(t *testing.T) {
	m, host, dir := newTestManager(t)
	if err := os.WriteFile(filepath.Join(dir, "P007.md"), []byte("# Plan\n\nText\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	host.viewports = []*workbench.DocumentViewport{{
		Source: "P007.md", Available: true, Selected: true,
		Intervals: []workbench.LineInterval{{Line: 3, To: 3}},
	}}
	message, viewport, err := m.openFile(context.Background(), openFileInput{Path: "P007.md", Line: 3})
	if err != nil {
		t.Fatal(err)
	}
	if len(host.views) != 1 || viewport == nil || viewport.Selected || viewport.Available || len(viewport.Intervals) != 0 {
		t.Fatalf("background viewport reads = %d, viewport = %+v", len(host.views), viewport)
	}
	if strings.Contains(message, "visible in a measured block") || strings.Contains(message, "scrolled") {
		t.Fatalf("background response claims visibility: %q", message)
	}

	host.viewports = []*workbench.DocumentViewport{{
		Source: "P007.md", Available: true, Selected: true,
		Intervals: []workbench.LineInterval{{Line: 3, To: 3}},
	}}
	message, viewport, err = m.openFile(context.Background(), openFileInput{Path: "P007.md", Line: 3, Foreground: boolPtr(true)})
	if err != nil {
		t.Fatal(err)
	}
	if viewport == nil || !viewport.Selected || !strings.Contains(message, "visible in a measured block") {
		t.Fatalf("selected response = %q, viewport = %+v", message, viewport)
	}
}

// Catches a reply that opens a faulty audit without telling the agent.
func TestOpenFileTellsTheAgentAboutAnAuditsProblems(t *testing.T) {
	const misspelt = "---\nsections: [Dashbord]\n---\n## Dashboard\n\n### F1 — One\n"
	const correct = "---\nsections: [Dashboard]\n---\n## Dashboard\n\n### F1 — One\n"
	seen := []workbench.LineInterval{{Line: 4, To: 6}}
	for _, tc := range []struct {
		name, path, body string
		line             int
		visible          []workbench.LineInterval
		opening          string
		want             bool
	}{
		{"whole document", "A1-screens.md", misspelt, 0, seen, "rendered in a pane the user can read", true},
		{"visible span", "A1-screens.md", misspelt, 6, seen, "visible in a measured block", true},
		{"unverified span", "A1-screens.md", misspelt, 6, nil, "could not be verified", true},
		{"no problems", "A1-screens.md", correct, 0, seen, "rendered in a pane the user can read", false},
		{"another kind", "S1-screens.md", misspelt, 0, seen, "rendered in a pane the user can read", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m, host, dir := newTestManager(t)
			if err := os.WriteFile(filepath.Join(dir, tc.path), []byte(tc.body), 0o644); err != nil {
				t.Fatal(err)
			}
			host.viewports = []*workbench.DocumentViewport{{Source: tc.path, Available: true, Selected: true, Intervals: tc.visible}}
			message, _, err := m.openFile(context.Background(), openFileInput{Path: tc.path, Line: tc.line, Foreground: boolPtr(true)})
			if err != nil {
				t.Fatal(err)
			}
			if !strings.Contains(message, tc.opening) {
				t.Errorf("message = %q, want the reply saying %q", message, tc.opening)
			}
			for _, sentence := range []string{
				`No heading is called "Dashbord".`,
				`"Dashboard" holds 1 finding but the frontmatter does not name it.`,
				"Fix them, then open the file again",
			} {
				if strings.Contains(message, sentence) != tc.want {
					t.Errorf("message = %q, want %q present: %v", message, sentence, tc.want)
				}
			}
		})
	}
}

func TestOpenFileOpensTheEditorWindowAndReplacesTheLastOne(t *testing.T) {
	m, host, dir := newTestManager(t)
	if err := os.WriteFile(filepath.Join(dir, "main.go"), []byte("package main\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	if _, _, err := m.openFile(ctx, openFileInput{Path: "main.go", Line: 7}); err != nil {
		t.Fatal(err)
	}
	if _, _, err := m.openFile(ctx, openFileInput{Path: "main.go"}); err != nil {
		t.Fatal(err)
	}
	realDir, err := filepath.EvalSymlinks(dir)
	if err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(realDir, "main.go")

	if len(host.opens) != 2 {
		t.Fatalf("opened %d windows, want 2", len(host.opens))
	}
	first := host.opens[0]
	if first.Kind != workbench.KindTerminal {
		t.Fatalf("editor window kind = %q, want %q", first.Kind, workbench.KindTerminal)
	}
	if want := testEditor.Args(path, 7); !slices.Equal(first.Command, want) {
		t.Fatalf("editor command = %v, want %v", first.Command, want)
	}
	if !first.CloseOnExit {
		t.Fatal("the editor window outlives the editor process")
	}
	if want := testEditor.Args(path, 1); !slices.Equal(host.opens[1].Command, want) {
		t.Fatalf("second editor command = %v, want %v", host.opens[1].Command, want)
	}
	if !slices.Equal(host.closes, []string{host.ids[0]}) {
		t.Fatalf("closed %v, want the first editor window %q", host.closes, host.ids[0])
	}
	if got := m.list(ctx); !slices.Equal(got, []string{editorWindowName}) {
		t.Fatalf("registry = %v, want [%s]", got, editorWindowName)
	}
}

// Showing the user a plan is the common case, and an editor is not how they read
// one.
func TestOpenFileRendersMarkdownInsteadOfLaunchingTheEditor(t *testing.T) {
	m, host, dir := newTestManager(t)
	body := "# Document panes\n\nThe pane is a tab.\n"
	if err := os.WriteFile(filepath.Join(dir, "P007.md"), []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
	host.viewports = []*workbench.DocumentViewport{{
		Source: "P007.md", Available: true, Selected: true,
		Intervals: []workbench.LineInterval{{Line: 3, To: 3}},
	}}
	message, viewport, err := m.openFile(context.Background(), openFileInput{Path: "P007.md", Foreground: boolPtr(true)})
	if err != nil {
		t.Fatal(err)
	}
	if viewport == nil || !viewport.Available {
		t.Fatalf("open viewport = %+v", viewport)
	}
	if len(host.opens) != 1 {
		t.Fatalf("opened %d windows, want 1", len(host.opens))
	}
	opts := host.opens[0]
	if opts.Kind != workbench.KindDocument || opts.Format != workbench.FormatMarkdown {
		t.Fatalf("markdown opened as a %q/%q", opts.Kind, opts.Format)
	}
	if opts.Content != body || opts.Source != "P007.md" {
		t.Fatalf("pane content = %q from %q", opts.Content, opts.Source)
	}
	if opts.Badge != "P007" || opts.Label != "Document panes" {
		t.Fatalf("pane tab = %q %q", opts.Badge, opts.Label)
	}
	if opts.Span != (workbench.LineSpan{}) {
		t.Fatalf("a pane nobody aimed carries a span: %+v", opts.Span)
	}
	if strings.Contains(message, "requested line") || strings.Contains(message, "scrolled") {
		t.Fatalf("the agent was told it requested a line or caused a scroll: %q", message)
	}
}

// A long document is no use open at the top when the agent means one passage of
// it, so the span travels to the pane and the agent is told what was marked.
func TestOpenFileAimsARenderedPaneAtTheLinesTheAgentAsksFor(t *testing.T) {
	m, host, dir := newTestManager(t)
	if err := os.WriteFile(filepath.Join(dir, "P007.md"), []byte("# Plan\n\nPhase 1.\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	host.viewports = []*workbench.DocumentViewport{
		{Source: "P007.md", Available: true, Selected: true, Intervals: []workbench.LineInterval{{Line: 7, To: 7}}},
		{Source: "P007.md", Available: true, Selected: true, Intervals: []workbench.LineInterval{{Line: 7, To: 19}}},
	}

	message, _, err := m.openFile(ctx, openFileInput{Path: "P007.md", Line: 7, Foreground: boolPtr(true)})
	if err != nil {
		t.Fatal(err)
	}
	if got := host.opens[0].Span; got != (workbench.LineSpan{Line: 7, Through: 7}) {
		t.Fatalf("pane span = %+v, want line 7 alone", got)
	}
	if !strings.Contains(message, "line 7") {
		t.Fatalf("message = %q, want the marked line named", message)
	}

	message, _, err = m.openFile(ctx, openFileInput{Path: "P007.md", Line: 7, Through: 19, Foreground: boolPtr(true)})
	if err != nil {
		t.Fatal(err)
	}
	if got := host.opens[1].Span; got != (workbench.LineSpan{Line: 7, Through: 19}) {
		t.Fatalf("pane span = %+v, want lines 7 to 19", got)
	}
	if !strings.Contains(message, "lines 7-19") {
		t.Fatalf("message = %q, want the marked range named", message)
	}
}

func TestOpenFileDoesNotClaimLiftedBlankOrPastEndLinesAreVisible(t *testing.T) {
	m, host, dir := newTestManager(t)
	if err := os.WriteFile(filepath.Join(dir, "P007.md"), []byte("# Plan\n\nPhase 1.\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	for _, line := range []int{1, 2, 99} {
		host.viewports = []*workbench.DocumentViewport{{
			Source: "P007.md", Available: true, Selected: true,
			Intervals: []workbench.LineInterval{{Line: 3, To: 3}},
		}}
		message, viewport, err := m.openFile(context.Background(), openFileInput{Path: "P007.md", Line: line, Foreground: boolPtr(true)})
		if err != nil {
			t.Fatal(err)
		}
		if strings.Contains(message, "scrolled") || strings.Contains(message, "marked") ||
			strings.Contains(message, "requested source range visible") {
			t.Fatalf("line %d response invents visibility: %q", line, message)
		}
		if !strings.Contains(message, fmt.Sprintf("requested line %d", line)) || !strings.Contains(message, "could not be verified") {
			t.Fatalf("line %d response is not explicit about the unverified target: %q", line, message)
		}
		if viewport == nil || len(viewport.Intervals) != 1 || viewport.Intervals[0].Line != 3 {
			t.Fatalf("line %d viewport = %+v", line, viewport)
		}
	}
}

// A workbench that could not resolve an editor still serves the tools: what
// qrouton renders itself opens as a pane, and only the rest is refused — one
// tool call at a time, rather than the whole session.
func TestOpenFileWithNoEditorRendersWhatItCanAndRefusesTheRest(t *testing.T) {
	dir := t.TempDir()
	host := &fakeHost{}
	m := newWindowManager(dir, launch.EditorCommand{}, host)
	shortViewportPoll(t, 8*time.Millisecond)
	for name, body := range map[string]string{"P007.md": "# Plan\n\nPhase 1.\n", "main.go": "package main\n"} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	ctx := context.Background()

	if _, _, err := m.openFile(ctx, openFileInput{Path: "P007.md"}); err != nil {
		t.Fatalf("a rendered pane needed an editor: %v", err)
	}
	if _, _, err := m.openFile(ctx, openFileInput{Path: "main.go"}); !errors.Is(err, launch.ErrNoEditor) {
		t.Fatalf("opening a source file with no editor = %v, want %v", err, launch.ErrNoEditor)
	}
	if len(host.opens) != 1 {
		t.Fatalf("opened %d windows, want only the rendered pane", len(host.opens))
	}
	if host.opens[0].Kind != workbench.KindDocument {
		t.Fatalf("the pane opened as a %q", host.opens[0].Kind)
	}
}

// The editor does not gate the server: an absent one reaches the handle, and
// only a malformed one stops the process.
func TestRunRefusesAMalformedEditorButNotAnAbsentOne(t *testing.T) {
	if err := Run(t.TempDir(), "", "{}"); !errors.Is(err, workbench.ErrHandleIncomplete) {
		t.Fatalf("an absent editor = %v, want the handle to be the only complaint", err)
	}
	if err := Run(t.TempDir(), "{", "{}"); !errors.Is(err, launch.ErrInvalidEditor) {
		t.Fatalf("a malformed editor = %v, want %v", err, launch.ErrInvalidEditor)
	}
}

func TestOpenFileTimesOutSuccessfullyWithAnUnavailableViewport(t *testing.T) {
	m, host, dir := newTestManager(t)
	shortViewportPoll(t, 8*time.Millisecond)
	if err := os.WriteFile(filepath.Join(dir, "P007.md"), []byte("# Plan\n\nPhase 1.\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	host.viewports = []*workbench.DocumentViewport{{Source: "P007.md", Intervals: []workbench.LineInterval{}}}
	message, viewport, err := m.openFile(context.Background(), openFileInput{Path: "P007.md", Line: 3})
	if err != nil {
		t.Fatal(err)
	}
	if viewport == nil || viewport.Available || viewport.Selected || viewport.Intervals == nil {
		t.Fatalf("timeout viewport = %+v", viewport)
	}
	if strings.Contains(message, "scrolled") || strings.Contains(message, "visible in a measured block") {
		t.Fatalf("timeout response claims visibility: %q", message)
	}
	if !strings.Contains(message, "could not be verified") || !strings.Contains(message, "not selected") {
		t.Fatalf("timeout response does not describe the unavailable viewport: %q", message)
	}
}

func TestOpenFilePollsPastUnavailableUntilTheRequestedBlockIsMeasured(t *testing.T) {
	m, host, dir := newTestManager(t)
	shortViewportPoll(t, 50*time.Millisecond)
	if err := os.WriteFile(filepath.Join(dir, "P007.md"), []byte("# Plan\n\nA paragraph\nstill the paragraph\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	host.viewports = []*workbench.DocumentViewport{
		{Source: "P007.md", Selected: true, Intervals: []workbench.LineInterval{}},
		{Source: "P007.md", Available: true, Selected: true,
			Intervals: []workbench.LineInterval{{Line: 3, To: 4}}},
	}
	message, viewport, err := m.openFile(context.Background(), openFileInput{Path: "P007.md", Line: 4, Foreground: boolPtr(true)})
	if err != nil {
		t.Fatal(err)
	}
	if len(host.views) < 2 {
		t.Fatalf("viewport was queried %d times, want at least two", len(host.views))
	}
	if viewport == nil || !viewport.Available || len(viewport.Intervals) != 1 || viewport.Intervals[0].To != 4 {
		t.Fatalf("eventual viewport = %+v", viewport)
	}
	if !strings.Contains(message, "scrolled") || !strings.Contains(message, "visible in a measured block") {
		t.Fatalf("measured response does not verify the requested block: %q", message)
	}
}

func TestRunCommandOpensATerminalWindowInTheResolvedCwd(t *testing.T) {
	m, host, dir := newTestManager(t)
	repo := filepath.Join(dir, "src", "app")
	if err := os.MkdirAll(repo, 0o755); err != nil {
		t.Fatal(err)
	}
	ctx := context.Background()
	if _, err := m.run(ctx, runCommandInput{Command: "npm run dev", Name: "dev", Cwd: "src/app"}); err != nil {
		t.Fatal(err)
	}
	realRepo, err := filepath.EvalSymlinks(repo)
	if err != nil {
		t.Fatal(err)
	}

	if len(host.opens) != 1 {
		t.Fatalf("opened %d windows, want 1", len(host.opens))
	}
	opts := host.opens[0]
	if opts.Kind != workbench.KindTerminal {
		t.Fatalf("command window kind = %q, want %q", opts.Kind, workbench.KindTerminal)
	}
	if opts.Cwd != realRepo {
		t.Fatalf("cwd = %q, want %q", opts.Cwd, realRepo)
	}
	if opts.Label != "dev" || opts.Icon != workbench.IconCommand || opts.CommandName != "" {
		t.Fatalf("command tab reads %q with icon %q, want the bare name and the command icon", opts.Label, opts.Icon)
	}
	if want := []string{shellBin, shellLoginFlag, "npm run dev"}; !slices.Equal(opts.Command, want) {
		t.Fatalf("command = %v, want %v", opts.Command, want)
	}
	if opts.CloseOnExit {
		t.Fatal("the command window discards its completed result")
	}
	if got := m.list(ctx); !slices.Equal(got, []string{"dev"}) {
		t.Fatalf("registry = %v, want [dev]", got)
	}
}

func TestRunCommandRejectsCwdEscapeReservedNameAndEmptyCommand(t *testing.T) {
	m, host, _ := newTestManager(t)
	for _, tc := range []struct {
		name  string
		input runCommandInput
		want  error
	}{
		{"a cwd outside the session", runCommandInput{Command: "ls", Cwd: "../"}, nil},
		{"the reserved editor name", runCommandInput{Command: "ls", Name: editorWindowName}, ErrReservedWindowName},
		{"an empty command", runCommandInput{Command: "   "}, ErrCommandRequired},
	} {
		t.Run(tc.name, func(t *testing.T) {
			_, err := m.run(context.Background(), tc.input)
			if err == nil {
				t.Fatalf("accepted %s", tc.name)
			}
			if tc.want != nil && !errors.Is(err, tc.want) {
				t.Fatalf("error = %v, want %v", err, tc.want)
			}
		})
	}
	if len(host.opens) != 0 {
		t.Fatalf("rejected calls opened %d windows", len(host.opens))
	}
}

func TestReadWindowReturnsTheHostsText(t *testing.T) {
	m, host, _ := newTestManager(t)
	host.text = "listening on :3000\n"
	ctx := context.Background()
	if _, err := m.run(ctx, runCommandInput{Command: "serve", Name: "server"}); err != nil {
		t.Fatal(err)
	}

	result, err := m.read(ctx, readWindowInput{Name: "server", Full: true})
	out, viewport := result.Output, result.Viewport
	if err != nil {
		t.Fatal(err)
	}
	if out != "listening on :3000" {
		t.Fatalf("read output = %q", out)
	}
	if viewport != nil {
		t.Fatalf("terminal read viewport = %+v", viewport)
	}
	want := readCall{id: host.ids[0], full: true}
	if len(host.reads) != 1 || host.reads[0] != want {
		t.Fatalf("reads = %v, want [%v]", host.reads, want)
	}
	if _, err := m.read(ctx, readWindowInput{Name: "missing"}); err == nil {
		t.Fatal("read of an unregistered window should error")
	}
}

func TestReadWindowKeepsTheTailOfALongWindow(t *testing.T) {
	m, host, _ := newTestManager(t)
	host.text = "HEAD" + strings.Repeat("x", readWindowLimit) + "TAIL"
	ctx := context.Background()
	if _, err := m.run(ctx, runCommandInput{Command: "serve", Name: "server"}); err != nil {
		t.Fatal(err)
	}

	result, err := m.read(ctx, readWindowInput{Name: "server"})
	out := result.Output
	if err != nil {
		t.Fatal(err)
	}
	if len(out) != len(truncatedPrefix)+readWindowLimit {
		t.Fatalf("read returned %d bytes, want %d", len(out), len(truncatedPrefix)+readWindowLimit)
	}
	if !strings.HasPrefix(out, truncatedPrefix) {
		t.Fatalf("truncated output does not say so: %q", out[:len(truncatedPrefix)])
	}
	if strings.Contains(out, "HEAD") || !strings.HasSuffix(out, "TAIL") {
		t.Fatal("read kept the head of the output rather than the tail")
	}
}

func TestReadWindowReportsAWindowWithNoOutput(t *testing.T) {
	m, host, _ := newTestManager(t)
	host.text = "\n  \n"
	ctx := context.Background()
	if _, err := m.run(ctx, runCommandInput{Command: "serve", Name: "server"}); err != nil {
		t.Fatal(err)
	}

	result, err := m.read(ctx, readWindowInput{Name: "server"})
	out := result.Output
	if err != nil {
		t.Fatal(err)
	}
	if want := fmt.Sprintf(noOutputFormat, "server"); out != want {
		t.Fatalf("read output = %q, want %q", out, want)
	}
}

func TestReadWindowReportsMarkdownViewportStates(t *testing.T) {
	for _, tc := range []struct {
		name     string
		viewport *workbench.DocumentViewport
		want     string
	}{
		{"unavailable", &workbench.DocumentViewport{Source: "P007.md", Selected: true, Intervals: []workbench.LineInterval{}}, viewportUnavailableSelected},
		{"measured empty", &workbench.DocumentViewport{Source: "P007.md", Available: true, Selected: true, Intervals: []workbench.LineInterval{}}, viewportMeasuredEmpty},
		{"disjoint", &workbench.DocumentViewport{Source: "P007.md", Available: true, Selected: true,
			Intervals: []workbench.LineInterval{{Line: 3, To: 5}, {Line: 12, To: 12}}},
			"visible source blocks: lines 3-5, line 12"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m, host, _ := newTestManager(t)
			_, err := m.open(context.Background(), editorWindowName, workbench.WindowOptions{
				Kind: workbench.KindDocument, Format: workbench.FormatMarkdown,
				Source: "P007.md", Content: "# Plan\n\nText\n",
			})
			if err != nil {
				t.Fatal(err)
			}
			host.text = "# Plan\n\nText\n"
			host.viewports = []*workbench.DocumentViewport{tc.viewport}
			result, err := m.read(context.Background(), readWindowInput{Name: editorWindowName})
			out, viewport := result.Output, result.Viewport
			if err != nil {
				t.Fatal(err)
			}
			if !strings.Contains(out, tc.want) {
				t.Fatalf("read output = %q, want %q", out, tc.want)
			}
			if viewport == nil || viewport.Source != "P007.md" || viewport.Intervals == nil {
				t.Fatalf("structured viewport = %+v", viewport)
			}
		})
	}
}

func TestReadWindowKeepsMarkdownViewportAfterTruncatedSource(t *testing.T) {
	m, host, _ := newTestManager(t)
	_, err := m.open(context.Background(), editorWindowName, workbench.WindowOptions{
		Kind: workbench.KindDocument, Format: workbench.FormatMarkdown, Source: "P007.md",
	})
	if err != nil {
		t.Fatal(err)
	}
	host.text = "HEAD" + strings.Repeat("x", readWindowLimit) + "TAIL"
	host.viewports = []*workbench.DocumentViewport{{
		Source: "P007.md", Available: true, Selected: true,
		Intervals: []workbench.LineInterval{{Line: 20, To: 24}},
	}}
	result, err := m.read(context.Background(), readWindowInput{Name: editorWindowName})
	out := result.Output
	if err != nil {
		t.Fatal(err)
	}
	if !strings.HasPrefix(out, truncatedPrefix) || strings.Contains(out, "HEAD") {
		t.Fatalf("source was not truncated from its head: %q", out[:len(truncatedPrefix)+8])
	}
	if !strings.Contains(out, "TAIL\n\n") || !strings.HasSuffix(out, "visible source blocks: lines 20-24.") {
		t.Fatalf("viewport summary did not survive source truncation: %q", out[len(out)-100:])
	}
}

func TestCloseWindowClosesItAndDropsItFromTheRegistry(t *testing.T) {
	m, host, _ := newTestManager(t)
	ctx := context.Background()
	if _, err := m.run(ctx, runCommandInput{Command: "tail -f log", Name: "logs"}); err != nil {
		t.Fatal(err)
	}

	if _, err := m.closeWindow(ctx, windowNameInput{Name: "logs"}); err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(host.closes, []string{host.ids[0]}) {
		t.Fatalf("closed %v, want [%s]", host.closes, host.ids[0])
	}
	if got := m.list(ctx); len(got) != 0 {
		t.Fatalf("registry = %v, want empty", got)
	}
	if _, err := m.closeWindow(ctx, windowNameInput{Name: "logs"}); err == nil {
		t.Fatal("closing an unknown window should error")
	}
}

// The registry is qrouton's own map and nothing in it learns that the user
// closed a window. Addressing a name whose window is gone must say so — and
// forget it — rather than handing a dead id to the workbench and surfacing that
// failure instead of a reason.
func TestReadAndClosePruneAWindowTheUserClosed(t *testing.T) {
	for _, tc := range []struct {
		name string
		call func(*windowManager) error
	}{
		{toolReadWindow, func(m *windowManager) error {
			_, err := m.read(context.Background(), readWindowInput{Name: "server"})
			return err
		}},
		{toolCloseWindow, func(m *windowManager) error {
			_, err := m.closeWindow(context.Background(), windowNameInput{Name: "server"})
			return err
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			m, host, _ := newTestManager(t)
			ctx := context.Background()
			if _, err := m.run(ctx, runCommandInput{Command: "serve", Name: "server"}); err != nil {
				t.Fatal(err)
			}
			host.drop(host.ids[0])

			err := tc.call(m)
			if err == nil {
				t.Fatal("addressing a window the user closed should fail")
			}
			if err.Error() != windowGone("server").Error() {
				t.Fatalf("error does not explain the window is gone: %v", err)
			}
			if got := m.list(ctx); len(got) != 0 {
				t.Fatalf("registry still holds a closed window: %v", got)
			}
		})
	}
}

func TestReadWindowKeepsALiveWindow(t *testing.T) {
	m, host, _ := newTestManager(t)
	host.text = "listening on :3000"
	ctx := context.Background()
	if _, err := m.run(ctx, runCommandInput{Command: "serve", Name: "server"}); err != nil {
		t.Fatal(err)
	}

	result, err := m.read(ctx, readWindowInput{Name: "server"})
	out := result.Output
	if err != nil {
		t.Fatal(err)
	}
	if out != "listening on :3000" {
		t.Fatalf("read output = %q", out)
	}
	if !slices.Equal(host.checks, []string{host.ids[0]}) {
		t.Fatalf("liveness checks = %v, want [%s]", host.checks, host.ids[0])
	}
	if got := m.list(ctx); !slices.Equal(got, []string{"server"}) {
		t.Fatalf("live window was pruned: %v", got)
	}
}

// A failing liveness check is not evidence of absence. Reading "closed" out of a
// workbench hiccup would have the agent reopen windows that are fine, so the
// window stays and the caller's own action reports whatever is actually wrong.
func TestReadWindowKeepsTheWindowWhenLivenessCannotBeChecked(t *testing.T) {
	m, host, _ := newTestManager(t)
	host.text = "listening on :3000"
	ctx := context.Background()
	if _, err := m.run(ctx, runCommandInput{Command: "serve", Name: "server"}); err != nil {
		t.Fatal(err)
	}
	host.existsErr = errors.New("workbench unreachable")

	if _, err := m.read(ctx, readWindowInput{Name: "server"}); err != nil {
		t.Fatalf("an unanswerable liveness check should not fail the read: %v", err)
	}
	if got := m.list(ctx); !slices.Equal(got, []string{"server"}) {
		t.Fatalf("window pruned on a failed liveness check: %v", got)
	}
}

func TestShowDiffOpensADocumentWindowForOneRepoAndForAllRepos(t *testing.T) {
	m, host, dir := newTestManager(t)
	app := filepath.Join(dir, "src", "app")
	clean := filepath.Join(dir, "src", "clean")
	for _, repo := range []string{app, clean} {
		gittest.Worktree(t, repo)
	}
	gittest.Run(t, app, "checkout", "-qb", "feature")
	gittest.WriteFile(t, app, "feature.txt", "feature-commit-line")
	gittest.Run(t, app, "add", "feature.txt")
	gittest.Run(t, app, "commit", "-qm", "feature")
	gittest.WriteFile(t, app, "staged.txt", "staged-change-line")
	gittest.Run(t, app, "add", "staged.txt")
	ctx := context.Background()

	if _, err := m.showDiff(ctx, showDiffInput{Repo: "src/app", Base: "main", Staged: true}); err != nil {
		t.Fatal(err)
	}
	single := host.opens[0]
	if single.Kind != workbench.KindDocument {
		t.Fatalf("diff window kind = %q, want %q", single.Kind, workbench.KindDocument)
	}
	if !strings.Contains(single.Content, "+feature-commit-line") || !strings.Contains(single.Content, "+staged-change-line") {
		t.Fatalf("diff against main missed the branch commit or the staged change:\n%s", single.Content)
	}
	if want := diffWindowName + diffWindowSeparator + "app"; single.Label != want || single.Icon != workbench.IconDocument {
		t.Fatalf("diff tab reads %q with icon %q, want %q and the document icon", single.Label, single.Icon, want)
	}
	if single.Format != workbench.FormatDiff {
		t.Fatalf("diff window format = %q, want %q; its window would render it as grey text", single.Format, workbench.FormatDiff)
	}
	if got := m.list(ctx); !slices.Equal(got, []string{"diff:app"}) {
		t.Fatalf("registry = %v, want [diff:app]", got)
	}

	if _, err := m.showDiff(ctx, showDiffInput{Staged: true}); err != nil {
		t.Fatal(err)
	}
	all := host.opens[1]
	if all.Kind != workbench.KindDocument || all.Format != workbench.FormatDiff {
		t.Fatalf("all-repos diff window = %+v", all)
	}
	if !strings.Contains(all.Content, "+staged-change-line") || strings.Contains(all.Content, "+feature-commit-line") {
		t.Fatalf("all-repos staged diff should hold the staged change alone:\n%s", all.Content)
	}
	if got := m.list(ctx); !slices.Equal(got, []string{diffWindowName, "diff:app"}) {
		t.Fatalf("registry = %v, want [%s diff:app]", got, diffWindowName)
	}

	if _, err := m.showDiff(ctx, showDiffInput{Repo: "src/clean", Base: "main", Staged: true}); err != nil {
		t.Fatal(err)
	}
	if got, want := host.opens[2].Content, fmt.Sprintf(emptyDiffFormat, "src/clean"); got != want {
		t.Fatalf("clean repo diff = %q, want %q", got, want)
	}

	if _, err := m.showDiff(ctx, showDiffInput{Repo: "../outside"}); err == nil {
		t.Fatal("accepted a repo path outside the session")
	}
}

// sessionRepo is src/<name> on a session branch cut from main, holding one
// commit and one uncommitted edit of its own. It returns the branch point.
func sessionRepo(t *testing.T, root, name string) (string, string) {
	t.Helper()
	dir := gittest.Worktree(t, filepath.Join(root, sessionpaths.SrcDirName, name))
	base := gittest.Head(t, dir)
	gittest.Run(t, dir, "checkout", "-qb", "session")
	commitLine(t, dir, name+"-commit.txt", name+"-commit-line")
	gittest.WriteFile(t, dir, "README.md", name+"-uncommitted-line")
	return dir, base
}

func commitLine(t *testing.T, dir, file, line string) {
	t.Helper()
	gittest.WriteFile(t, dir, file, line)
	gittest.Run(t, dir, "add", file)
	gittest.Run(t, dir, "commit", "-qm", line)
}

func listedRepo(name string, role session.RepoRole, defaultBranch, baseBranch string) session.ManifestRepo {
	return session.ManifestRepo{Name: name, Org: "org", Role: role, Branch: "session",
		DefaultBranch: defaultBranch, BaseBranch: baseBranch,
		WorktreePath: filepath.Join(sessionpaths.SrcDirName, name)}
}

func writeRepos(t *testing.T, root string, repos ...session.ManifestRepo) {
	t.Helper()
	if err := session.WriteManifest(root, session.Manifest{Slug: "s", Repos: repos}); err != nil {
		t.Fatal(err)
	}
}

func requireDiffLines(t *testing.T, content string, present, absent []string) {
	t.Helper()
	for _, line := range present {
		if !strings.Contains(content, "+"+line) {
			t.Errorf("diff is missing +%s:\n%s", line, content)
		}
	}
	for _, line := range absent {
		if strings.Contains(content, line) {
			t.Errorf("diff holds %s:\n%s", line, content)
		}
	}
}

// Catches the default comparing the working tree with the index, which shows
// "No changes" once the branch's work is committed.
func TestShowDiffDefaultShowsCommittedAndUncommittedBranchWork(t *testing.T) {
	m, host, root := newTestManager(t)
	_, base := sessionRepo(t, root, "app")
	writeRepos(t, root, listedRepo("app", session.RepoRoleEditing, "main", ""))
	ctx := context.Background()

	for i, input := range []showDiffInput{{}, {Repo: "src/app"}} {
		message, err := m.showDiff(ctx, input)
		if err != nil {
			t.Fatal(err)
		}
		requireDiffLines(t, host.opens[i].Content, []string{"app-commit-line", "app-uncommitted-line"}, nil)
		if want := "src/app vs merge base with origin/main (" + base[:7] + ")"; !strings.Contains(message, want) {
			t.Errorf("message %q does not name %q", message, want)
		}
	}
}

// Catches resolving a non-default base as a local branch, which a worktree
// lacks, or measuring from the default branch instead.
func TestShowDiffMeasuresANonDefaultBaseFromItsOwnMergeBase(t *testing.T) {
	m, host, root := newTestManager(t)
	app := gittest.Worktree(t, filepath.Join(root, sessionpaths.SrcDirName, "app"))
	commitLine(t, app, "release.txt", "release-before-branch-point")
	gittest.Run(t, app, "update-ref", "refs/remotes/origin/release", "HEAD")
	gittest.Run(t, app, "update-ref", "-d", "refs/remotes/origin/main")
	gittest.Run(t, app, "checkout", "-qb", "session")
	commitLine(t, app, "session.txt", "session-commit-line")
	writeRepos(t, root, listedRepo("app", session.RepoRoleEditing, "main", "release"))

	message, err := m.showDiff(context.Background(), showDiffInput{})
	if err != nil {
		t.Fatal(err)
	}
	requireDiffLines(t, host.opens[0].Content, []string{"session-commit-line"}, []string{"release-before-branch-point"})
	if !strings.Contains(message, "merge base with origin/release") {
		t.Errorf("message does not name origin/release: %s", message)
	}
}

// Catches one repo's base applied to every repo in the all-repos form.
func TestShowDiffGivesEachRepoItsOwnMergeBase(t *testing.T) {
	m, host, root := newTestManager(t)
	sessionRepo(t, root, "app")
	tool := gittest.Worktree(t, filepath.Join(root, sessionpaths.SrcDirName, "tool"))
	commitLine(t, tool, "trunk.txt", "trunk-before-branch-point")
	gittest.Run(t, tool, "update-ref", "refs/remotes/origin/trunk", "HEAD")
	gittest.Run(t, tool, "checkout", "-qb", "session")
	commitLine(t, tool, "tool.txt", "tool-commit-line")
	writeRepos(t, root,
		listedRepo("app", session.RepoRoleEditing, "main", ""),
		listedRepo("tool", session.RepoRoleEditing, "trunk", ""))

	if _, err := m.showDiff(context.Background(), showDiffInput{}); err != nil {
		t.Fatal(err)
	}
	content := host.opens[0].Content
	requireDiffLines(t, content, []string{"app-commit-line", "tool-commit-line"}, []string{"trunk-before-branch-point"})
	for _, header := range []string{"=== src/app/ ===", "=== src/tool/ ==="} {
		if !strings.Contains(content, header) {
			t.Errorf("diff is missing header %q:\n%s", header, content)
		}
	}
}

// Catches the all-repos form diffing pinned reference checkouts. Named
// explicitly, a reference repo is still diffed.
func TestShowDiffLeavesReferenceReposOutOfAllRepos(t *testing.T) {
	m, host, root := newTestManager(t)
	sessionRepo(t, root, "app")
	docs := gittest.Worktree(t, filepath.Join(root, sessionpaths.SrcDirName, "docs"))
	gittest.WriteFile(t, docs, "README.md", "reference-edit-line")
	writeRepos(t, root,
		listedRepo("app", session.RepoRoleEditing, "main", ""),
		listedRepo("docs", session.RepoRoleReference, "main", ""))
	ctx := context.Background()

	if _, err := m.showDiff(ctx, showDiffInput{}); err != nil {
		t.Fatal(err)
	}
	requireDiffLines(t, host.opens[0].Content, []string{"app-commit-line"}, []string{"src/docs", "reference-edit-line"})

	if _, err := m.showDiff(ctx, showDiffInput{Repo: "src/docs"}); err != nil {
		t.Fatal(err)
	}
	requireDiffLines(t, host.opens[1].Content, []string{"reference-edit-line"}, nil)
}

// Catches a header printed for every repo, which kept the all-repos text from
// ever reading as empty.
func TestShowDiffReportsNoChangesWhenEveryRepoSitsAtItsMergeBase(t *testing.T) {
	m, host, root := newTestManager(t)
	for _, name := range []string{"app", "tool"} {
		gittest.Worktree(t, filepath.Join(root, sessionpaths.SrcDirName, name))
	}
	writeRepos(t, root,
		listedRepo("app", session.RepoRoleEditing, "main", ""),
		listedRepo("tool", session.RepoRoleEditing, "main", ""))

	if _, err := m.showDiff(context.Background(), showDiffInput{}); err != nil {
		t.Fatal(err)
	}
	if got, want := host.opens[0].Content, "No changes in all session repos."; got != want {
		t.Fatalf("clean session diff = %q, want %q", got, want)
	}
}

// Catches unstaged drifting from the working tree against the index, or
// silently accepting a second comparison.
func TestShowDiffUnstagedComparesTheWorkingTreeWithTheIndex(t *testing.T) {
	m, host, root := newTestManager(t)
	app, _ := sessionRepo(t, root, "app")
	gittest.WriteFile(t, app, "staged.txt", "staged-change-line")
	gittest.Run(t, app, "add", "staged.txt")
	writeRepos(t, root, listedRepo("app", session.RepoRoleEditing, "main", ""))
	ctx := context.Background()

	if _, err := m.showDiff(ctx, showDiffInput{Repo: "src/app", Unstaged: true}); err != nil {
		t.Fatal(err)
	}
	requireDiffLines(t, host.opens[0].Content, []string{"app-uncommitted-line"}, []string{"app-commit-line", "staged-change-line"})

	for _, input := range []showDiffInput{{Unstaged: true, Staged: true}, {Unstaged: true, Base: "main"}} {
		if _, err := m.showDiff(ctx, input); !errors.Is(err, ErrDiffUnstagedMixed) {
			t.Errorf("showDiff(%+v) err = %v, want %v", input, err, ErrDiffUnstagedMixed)
		}
	}
	if len(host.opens) != 1 {
		t.Fatalf("a rejected call opened a window: %d opens", len(host.opens))
	}
}

// Catches a base reaching git as an option: --output would make git write a file.
func TestShowDiffRejectsADashPrefixedBase(t *testing.T) {
	m, host, root := newTestManager(t)
	sessionRepo(t, root, "app")
	written := filepath.Join(t.TempDir(), "written")
	for _, base := range []string{"-p", " --output=" + written} {
		for _, input := range []showDiffInput{{Base: base}, {Repo: "src/app", Base: base}} {
			if _, err := m.showDiff(context.Background(), input); !errors.Is(err, ErrDiffBaseOption) {
				t.Errorf("showDiff(%+v) err = %v, want %v", input, err, ErrDiffBaseOption)
			}
		}
	}
	if len(host.opens) != 0 {
		t.Fatalf("a rejected base opened a window: %d opens", len(host.opens))
	}
	if _, err := os.Stat(written); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("git wrote %s: %v", written, err)
	}
}

// Catches an unlisted worktree vanishing, falling back to the index instead of
// HEAD, or falling back without saying so.
func TestShowDiffFallsBackToHeadForAnUnlistedRepo(t *testing.T) {
	m, host, root := newTestManager(t)
	sessionRepo(t, root, "app")
	stray, _ := sessionRepo(t, root, "stray")
	gittest.WriteFile(t, stray, "staged.txt", "stray-staged-line")
	gittest.Run(t, stray, "add", "staged.txt")
	writeRepos(t, root, listedRepo("app", session.RepoRoleEditing, "main", ""))

	message, err := m.showDiff(context.Background(), showDiffInput{})
	if err != nil {
		t.Fatal(err)
	}
	requireDiffLines(t, host.opens[0].Content,
		[]string{"app-commit-line", "stray-uncommitted-line", "stray-staged-line"}, []string{"stray-commit-line"})
	if want := "src/stray vs HEAD, because the manifest does not list it"; !strings.Contains(message, want) {
		t.Errorf("message %q does not name the fallback %q", message, want)
	}
}

// Catches the unstaged option dropping out of the advertised schema, or
// becoming required.
func TestShowDiffSchemaOffersOptionalUnstaged(t *testing.T) {
	tool := listedTools(t, newMCPServer(t.TempDir(), testEditor, &fakeHost{}, session.ModeRPI))[toolShowDiff]
	schema := structuredOutput(t, tool.InputSchema)
	properties, _ := schema["properties"].(map[string]any)
	if _, ok := properties["unstaged"]; !ok {
		t.Fatalf("show_diff schema lacks unstaged: %v", properties)
	}
	required, _ := schema["required"].([]any)
	if slices.Contains(required, any("unstaged")) {
		t.Fatal("show_diff makes unstaged required")
	}
}

func TestNotifyOpensADurableAttentionTab(t *testing.T) {
	m, host, _ := newTestManager(t)
	ctx := context.Background()

	if _, err := m.notify(ctx, notifyInput{Message: "build finished"}); err != nil {
		t.Fatal(err)
	}
	opts := host.opens[0]
	if opts.Kind != workbench.KindDocument {
		t.Fatalf("toast kind = %q, want %q", opts.Kind, workbench.KindDocument)
	}
	if !opts.Attention {
		t.Fatal("notification tab does not request attention")
	}
	if opts.Label != notifyWindowLabel || opts.Icon != "" {
		t.Fatalf("toast tab reads %q with icon %q, want %q and none", opts.Label, opts.Icon, notifyWindowLabel)
	}
	if opts.Content != "build finished" {
		t.Fatalf("toast content = %q", opts.Content)
	}
	if opts.Format != "" {
		t.Fatalf("the toast declared the %q format; only show_diff does", opts.Format)
	}
	if _, err := m.notify(ctx, notifyInput{Message: "  "}); !errors.Is(err, ErrMessageRequired) {
		t.Fatalf("empty message error = %v, want ErrMessageRequired", err)
	}
}

// The picker is the running workbench's to draw, over the session escalate
// names. Nothing is spawned and nothing takes the keyboard, so the tool opens no
// window at all.
func TestEscalateQueuesThePickerOnItsOwnSessionAndOpensNoWindow(t *testing.T) {
	m, host, dir := newTestManager(t)
	shortEscalatePoll(t, escalateCeiling)

	// A cancelled stanza lets escalate return promptly once its poll notices it,
	// so the test doesn't wait out the full timeout.
	go func() {
		time.Sleep(20 * time.Millisecond)
		_ = session.WriteManifest(dir, session.Manifest{
			Escalation: &session.EscalationOutcome{Status: session.EscalationCancelled, At: time.Now()},
		})
	}()

	before := time.Now()
	message, err := m.escalate(context.Background(), escalateInput{Name: "webhook retry", BranchPrefix: "fix"})
	if err != nil {
		t.Fatal(err)
	}
	if message != escalationCancelledMessage {
		t.Fatalf("message = %q, want the cancelled message", message)
	}
	if len(host.opens) != 0 {
		t.Fatalf("escalate opened %+v; the workbench draws the picker itself", host.opens)
	}
	if len(host.pickers) != 1 || host.pickers[0].SessionRoot != dir {
		t.Fatalf("escalate queued %+v, want one request for its own session", host.pickers)
	}
	// A session with no repositories yet has no branch, so the picker needs the
	// name and prefix the agent proposed to cut one.
	if got := host.pickers[0]; got.Name != "webhook retry" || got.Prefix != "fix" {
		t.Fatalf("queued request = %+v, want the name and prefix escalate was given", got)
	}
	// The deadline travels with the request, so the workbench never draws a picker
	// whose answer nothing is waiting for.
	if got := host.pickers[0].Deadline; !got.After(before) {
		t.Fatalf("queued deadline = %s, want one ahead of the request", got)
	}
}

func TestEscalateReportsAWorkbenchThatCannotDrawThePicker(t *testing.T) {
	m, host, _ := newTestManager(t)
	host.pickerErr = errors.New("unreachable")
	if _, err := m.escalate(context.Background(), escalateInput{Name: "webhook retry"}); err == nil {
		t.Fatal("escalate succeeded with no workbench to draw the picker")
	}
}

func TestEscalateRejectsBlankName(t *testing.T) {
	m, _, _ := newTestManager(t)
	if _, err := m.escalate(context.Background(), escalateInput{Name: "   "}); !errors.Is(err, ErrNameRequired) {
		t.Fatalf("blank name error = %v, want ErrNameRequired", err)
	}
}

func TestEscalateBlocksUntilConfirmed(t *testing.T) {
	m, _, dir := newTestManager(t)
	shortEscalatePoll(t, escalateCeiling)

	start := time.Now()
	go func() {
		time.Sleep(40 * time.Millisecond)
		_ = session.WriteManifest(dir, session.Manifest{
			Escalation: &session.EscalationOutcome{Status: session.EscalationConfirmed, At: time.Now()},
		})
	}()

	message, err := m.escalate(context.Background(), escalateInput{Name: "webhook retry"})
	if err != nil {
		t.Fatal(err)
	}
	if elapsed := time.Since(start); elapsed < 40*time.Millisecond {
		t.Fatalf("escalate returned after %s, before the confirmed stanza landed", elapsed)
	}
	if message != escalationConfirmedMessage {
		t.Fatalf("message = %q, want the confirmed message", message)
	}
}

func TestEscalateBlocksUntilCancelled(t *testing.T) {
	m, _, dir := newTestManager(t)
	shortEscalatePoll(t, escalateCeiling)

	start := time.Now()
	go func() {
		time.Sleep(40 * time.Millisecond)
		_ = session.WriteManifest(dir, session.Manifest{
			Escalation: &session.EscalationOutcome{Status: session.EscalationCancelled, At: time.Now()},
		})
	}()

	message, err := m.escalate(context.Background(), escalateInput{Name: "webhook retry"})
	if err != nil {
		t.Fatal(err)
	}
	if elapsed := time.Since(start); elapsed < 40*time.Millisecond {
		t.Fatalf("escalate returned after %s, before the cancelled stanza landed", elapsed)
	}
	if message != escalationCancelledMessage {
		t.Fatalf("message = %q, want the cancelled message", message)
	}
}

func TestEscalateTimesOutWhenPickerStaysOpen(t *testing.T) {
	m, _, _ := newTestManager(t)
	shortEscalatePoll(t, 20*time.Millisecond)

	message, err := m.escalate(context.Background(), escalateInput{Name: "webhook retry"})
	if err != nil {
		t.Fatal(err)
	}
	if message != escalationTimeoutMessage {
		t.Fatalf("message = %q, want the timeout message", message)
	}
}

func TestListWindowsSortsNamesAndDropsClosedOnes(t *testing.T) {
	m, host, _ := newTestManager(t)
	ctx := context.Background()
	for _, name := range []string{"tests", "dev"} {
		if _, err := m.run(ctx, runCommandInput{Command: "serve", Name: name}); err != nil {
			t.Fatal(err)
		}
	}

	if got := m.list(ctx); !slices.Equal(got, []string{"dev", "tests"}) {
		t.Fatalf("list = %v, want [dev tests]", got)
	}
	host.drop(host.ids[0])
	if got := m.list(ctx); !slices.Equal(got, []string{"dev"}) {
		t.Fatalf("list = %v, want [dev] once the tests window is gone", got)
	}
}

// An unreadable window list is not evidence any window is gone, so the registry
// stands rather than emptying itself on a workbench hiccup.
func TestListWindowsKeepsEverythingWhenTheHostCannotList(t *testing.T) {
	m, host, _ := newTestManager(t)
	ctx := context.Background()
	if _, err := m.run(ctx, runCommandInput{Command: "serve", Name: "dev"}); err != nil {
		t.Fatal(err)
	}
	host.listErr = errors.New("workbench unreachable")

	if got := m.list(ctx); !slices.Equal(got, []string{"dev"}) {
		t.Fatalf("list = %v, want [dev]", got)
	}
	if host.lists != 1 {
		t.Fatalf("host asked for its window list %d times, want 1", host.lists)
	}
}

// A window tool waiting on the desktop process holds up its own caller and
// nothing else: the registry lock is not carried across the socket round trip.
func TestASlowOpenDoesNotStallTheOtherWindowTools(t *testing.T) {
	m, host, _ := newTestManager(t)
	ctx := context.Background()
	if _, err := m.run(ctx, runCommandInput{Command: "serve", Name: "dev"}); err != nil {
		t.Fatal(err)
	}

	entered, release := host.blockOpen()
	defer release()
	slow := make(chan error, 1)
	go func() {
		_, err := m.run(ctx, runCommandInput{Command: "build", Name: "build"})
		slow <- err
	}()
	<-entered

	done := make(chan []string, 1)
	go func() {
		names := m.list(ctx)
		if _, err := m.closeWindow(ctx, windowNameInput{Name: "dev"}); err != nil {
			t.Error(err)
		}
		done <- names
	}()
	select {
	case names := <-done:
		if !slices.Equal(names, []string{"dev"}) {
			t.Fatalf("list = %v, want [dev] while an open is in flight", names)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("list_windows and close_window blocked behind an open that had not returned")
	}

	release()
	if err := <-slow; err != nil {
		t.Fatal(err)
	}
}

// Two opens racing on one name settle on the later claim, and the window the
// slower one opened is closed rather than left adrift.
func TestConcurrentOpensOfOneNameKeepTheLaterClaim(t *testing.T) {
	m, host, _ := newTestManager(t)
	ctx := context.Background()

	entered, release := host.blockOpen()
	defer release()
	slow := make(chan error, 1)
	go func() {
		_, err := m.run(ctx, runCommandInput{Command: "first", Name: "dev"})
		slow <- err
	}()
	<-entered

	second := make(chan error, 1)
	go func() {
		_, err := m.run(ctx, runCommandInput{Command: "second", Name: "dev"})
		second <- err
	}()
	select {
	case err := <-second:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("a second open on the same name blocked behind the first")
	}
	winner, err := m.liveWindow(ctx, "dev")
	if err != nil {
		t.Fatal(err)
	}

	release()
	if err := <-slow; err != nil {
		t.Fatal(err)
	}
	got, err := m.liveWindow(ctx, "dev")
	if err != nil || got != winner {
		t.Fatalf("dev resolves to %q (%v), want the later open's window %q", got, err, winner)
	}
	loser := host.ids[len(host.ids)-1]
	if loser == winner || !slices.Contains(host.closes, loser) {
		t.Fatalf("window %q from the earlier open was left adrift; closes = %v", loser, host.closes)
	}
	if names := m.list(ctx); !slices.Equal(names, []string{"dev"}) {
		t.Fatalf("list = %v, want [dev]", names)
	}
}

// A refused open leaves no name behind for the agent to read from.
func TestAFailedOpenRegistersNothing(t *testing.T) {
	m, host, _ := newTestManager(t)
	ctx := context.Background()
	host.openErr = errors.New("workbench unreachable")

	if _, err := m.run(ctx, runCommandInput{Command: "serve", Name: "dev"}); err == nil {
		t.Fatal("run reported a window the host refused to open")
	}
	if names := m.list(ctx); len(names) != 0 {
		t.Fatalf("list = %v, want no windows", names)
	}
	if _, err := m.read(ctx, readWindowInput{Name: "dev"}); err == nil {
		t.Fatal("read found a window the host never opened")
	}
}

// The window tools are the same in both modes; escalate is the assistant's
// alone, because the orchestrator's own prompt tells it it has no such tool and
// the workflow it would escalate into is the one it is already running.
func TestMCPServerAdvertisesExactlyTheWindowTools(t *testing.T) {
	window := []string{
		ToolOpenFile, toolOpenAssets, toolFocusAsset, toolRunCommand, toolReadWindow, toolShowDiff,
		toolNotify, toolCloseWindow, toolListWindows, toolSetSummary, toolCreateArtefact, toolReportBug,
	}
	for _, tc := range []struct {
		mode session.SessionMode
		want []string
	}{
		{session.ModeAssistant, append(slices.Clone(window), toolEscalate)},
		{session.ModeRPI, window},
	} {
		t.Run(string(tc.mode), func(t *testing.T) {
			advertised := advertisedTools(t, newMCPServer(t.TempDir(), testEditor, &fakeHost{}, tc.mode))
			for _, name := range tc.want {
				if !advertised[name] {
					t.Errorf("tool %q was not advertised", name)
				}
				delete(advertised, name)
			}
			for name := range advertised {
				t.Errorf("tool %q is advertised but no longer part of the surface", name)
			}
		})
	}
}

func advertisedTools(t *testing.T, server *mcp.Server) map[string]bool {
	t.Helper()
	advertised := map[string]bool{}
	for name := range listedTools(t, server) {
		advertised[name] = true
	}
	return advertised
}

func listedTools(t *testing.T, server *mcp.Server) map[string]*mcp.Tool {
	t.Helper()
	ctx := context.Background()
	client := mcp.NewClient(&mcp.Implementation{Name: "test", Version: "1"}, nil)
	serverTransport, clientTransport := mcp.NewInMemoryTransports()
	ss, err := server.Connect(ctx, serverTransport, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer ss.Close()
	cs, err := client.Connect(ctx, clientTransport, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()

	advertised := map[string]*mcp.Tool{}
	for tool, err := range cs.Tools(ctx, nil) {
		if err != nil {
			t.Fatal(err)
		}
		advertised[tool.Name] = tool
	}
	return advertised
}

func TestOpeningToolSchemasExposeOptionalForeground(t *testing.T) {
	tools := listedTools(t, newMCPServer(t.TempDir(), testEditor, &fakeHost{}, session.ModeRPI))
	want := map[string]bool{ToolOpenFile: true, toolOpenAssets: true, toolRunCommand: true, toolShowDiff: true, toolNotify: true}
	for name, tool := range tools {
		schema := structuredOutput(t, tool.InputSchema)
		properties, _ := schema["properties"].(map[string]any)
		foreground, present := properties["foreground"]
		if present != want[name] {
			t.Errorf("tool %q foreground schema = %v, want %v", name, present, want[name])
			continue
		}
		if !present {
			continue
		}
		property, _ := foreground.(map[string]any)
		if description, _ := property["description"].(string); !strings.Contains(description, "Sparse logical-selection override") {
			t.Errorf("tool %q foreground description = %q", name, description)
		}
		required, _ := schema["required"].([]any)
		for _, required := range required {
			if required == "foreground" {
				t.Errorf("tool %q makes foreground required", name)
			}
		}
	}
}

// The mode comes off disk, so a session escalated before this server started
// gets the surface its fresh orchestrator prompt describes. An unreadable
// manifest is not a licence to hand out the assistant's tool.
func TestServerModeFollowsTheManifest(t *testing.T) {
	for _, tc := range []struct {
		name     string
		manifest *session.Manifest
		want     session.SessionMode
	}{
		{"assistant", &session.Manifest{Mode: session.ModeAssistant}, session.ModeAssistant},
		{"rpi", &session.Manifest{Mode: session.ModeRPI}, session.ModeRPI},
		{"unset", &session.Manifest{}, session.ModeRPI},
		{"no manifest", nil, session.ModeRPI},
	} {
		t.Run(tc.name, func(t *testing.T) {
			dir := t.TempDir()
			if tc.manifest != nil {
				if err := session.WriteManifest(dir, *tc.manifest); err != nil {
					t.Fatal(err)
				}
			}
			if got := sessionMode(dir); got != tc.want {
				t.Fatalf("sessionMode = %q, want %q", got, tc.want)
			}
			advertised := advertisedTools(t, newMCPServer(dir, testEditor, &fakeHost{}, sessionMode(dir)))
			if advertised[toolEscalate] != (tc.want == session.ModeAssistant) {
				t.Fatalf("%s session advertises %s = %v", tc.want, toolEscalate, advertised[toolEscalate])
			}
		})
	}
}

func TestMCPHandlersReturnStructuredMarkdownViewports(t *testing.T) {
	ctx := context.Background()
	dir := t.TempDir()
	if err := os.WriteFile(filepath.Join(dir, "P007.md"), []byte("# Plan\n\nText\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	host := &fakeHost{viewports: []*workbench.DocumentViewport{{
		Source: "P007.md", Available: true, Selected: true,
		Intervals: []workbench.LineInterval{{Line: 3, To: 3}},
	}}}
	server := newMCPServer(dir, testEditor, host, session.ModeAssistant)
	client := mcp.NewClient(&mcp.Implementation{Name: "test", Version: "1"}, nil)
	serverTransport, clientTransport := mcp.NewInMemoryTransports()
	ss, err := server.Connect(ctx, serverTransport, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer ss.Close()
	cs, err := client.Connect(ctx, clientTransport, nil)
	if err != nil {
		t.Fatal(err)
	}
	defer cs.Close()

	opened, err := cs.CallTool(ctx, &mcp.CallToolParams{
		Name: ToolOpenFile, Arguments: openFileInput{Path: "P007.md", Line: 3, Foreground: boolPtr(true)},
	})
	if err != nil || opened.IsError {
		t.Fatalf("open_file = %+v, %v", opened, err)
	}
	openOutput := structuredOutput(t, opened.StructuredContent)
	assertStructuredViewport(t, openOutput["viewport"], true, true, 3, 3)

	host.mu.Lock()
	host.text = "# Plan\n\nText\n"
	host.viewports = []*workbench.DocumentViewport{{
		Source: "P007.md", Available: true, Selected: true,
		Intervals: []workbench.LineInterval{},
	}}
	host.mu.Unlock()
	read, err := cs.CallTool(ctx, &mcp.CallToolParams{
		Name: toolReadWindow, Arguments: readWindowInput{Name: editorWindowName},
	})
	if err != nil || read.IsError {
		t.Fatalf("read_window = %+v, %v", read, err)
	}
	readOutput := structuredOutput(t, read.StructuredContent)
	assertStructuredViewport(t, readOutput["viewport"], true, true, 0, 0)
	if output, ok := readOutput["output"].(string); !ok || !strings.Contains(output, viewportMeasuredEmpty) {
		t.Fatalf("structured read output = %#v", readOutput["output"])
	}
}

func structuredOutput(t *testing.T, value any) map[string]any {
	t.Helper()
	body, err := json.Marshal(value)
	if err != nil {
		t.Fatal(err)
	}
	var output map[string]any
	if err := json.Unmarshal(body, &output); err != nil {
		t.Fatal(err)
	}
	return output
}

func assertStructuredViewport(t *testing.T, value any, available, selected bool, line, to int) {
	t.Helper()
	viewport, ok := value.(map[string]any)
	if !ok {
		t.Fatalf("viewport = %#v", value)
	}
	if viewport["source"] != "P007.md" || viewport["available"] != available || viewport["selected"] != selected {
		t.Fatalf("viewport fields = %#v", viewport)
	}
	intervals, ok := viewport["intervals"].([]any)
	if !ok {
		t.Fatalf("viewport intervals = %#v", viewport["intervals"])
	}
	if line == 0 {
		if len(intervals) != 0 {
			t.Fatalf("viewport intervals = %#v, want empty", intervals)
		}
		return
	}
	if len(intervals) != 1 {
		t.Fatalf("viewport intervals = %#v", intervals)
	}
	interval := intervals[0].(map[string]any)
	if interval["line"] != float64(line) || interval["to"] != float64(to) {
		t.Fatalf("viewport interval = %#v, want %d-%d", interval, line, to)
	}
}

func TestEscalatePrefixSchemaEnumeratesTheAssemblyPrefixes(t *testing.T) {
	tool := listedTools(t, newMCPServer(t.TempDir(), testEditor, &fakeHost{}, session.ModeAssistant))[toolEscalate]
	schema := structuredOutput(t, tool.InputSchema)
	properties := schema["properties"].(map[string]any)
	description := properties["branch_prefix"].(map[string]any)["description"]
	prefixes := assembly.Prefixes()
	if want := "one of " + strings.Join(prefixes, ", "); description != want {
		t.Fatalf("branch_prefix description = %q, want %q", description, want)
	}
	if want := "(one of " + strings.Join(prefixes, ", ") + ")"; !strings.Contains(tool.Description, want) {
		t.Fatalf("escalate description does not list %q", want)
	}
}

func (h *fakeHost) FocusAsset(_ context.Context, id string, index int) (workbench.AssetSelection, error) {
	h.mu.Lock()
	entered, gate := h.focusEntered, h.focusGate
	h.focusEntered, h.focusGate = nil, nil
	h.mu.Unlock()
	if gate != nil {
		close(entered)
		<-gate
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	h.focuses = append(h.focuses, struct {
		id    string
		index int
	}{id, index})
	if h.focusErr != nil {
		return workbench.AssetSelection{}, h.focusErr
	}
	for i, candidate := range h.ids {
		if candidate != id || !h.live[id] {
			continue
		}
		opts := h.opens[i]
		if opts.Format != workbench.FormatAssets || index < 1 || index > len(opts.Assets) {
			return workbench.AssetSelection{}, fmt.Errorf("invalid asset selection")
		}
		return workbench.AssetSelection{CurrentIndex: index, Count: len(opts.Assets), Revision: uint64(len(h.focuses) + 1)}, nil
	}
	return workbench.AssetSelection{}, fmt.Errorf("missing gallery")
}

func TestFocusAssetAddressesOneLiveIDWithoutOpeningOrRetargeting(t *testing.T) {
	ctx := context.Background()
	host := &fakeHost{}
	manager := newWindowManager(t.TempDir(), testEditor, host)
	id, err := manager.open(ctx, "gallery", workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets, Assets: []workbench.AssetRef{{Source: "z.png"}, {Source: "a.png"}, {Source: "z.png"}}})
	if err != nil {
		t.Fatal(err)
	}
	for _, index := range []int{1, 3} {
		message, err := manager.focusAsset(ctx, focusAssetInput{Name: " gallery ", Index: index})
		if err != nil || !strings.Contains(message, fmt.Sprintf("asset %d of 3", index)) {
			t.Fatalf("focus = %q, %v", message, err)
		}
	}
	for _, index := range []int{0, -1, 4} {
		if _, err := manager.focusAsset(ctx, focusAssetInput{Name: "gallery", Index: index}); err == nil {
			t.Fatal("accepted invalid index")
		}
	}
	host.focusErr = errors.New("closed during focus")
	if _, err := manager.focusAsset(ctx, focusAssetInput{Name: "gallery", Index: 2}); err == nil {
		t.Fatal("ignored failed host focus")
	}
	if len(host.opens) != 1 || len(host.closes) != 0 {
		t.Fatal("focus reopened a tab")
	}
	for _, call := range host.focuses {
		if call.id != id {
			t.Fatal("focus changed target")
		}
	}
}

func TestFocusAssetDoesNotFollowAReplacement(t *testing.T) {
	ctx := context.Background()
	host := &fakeHost{}
	manager := newWindowManager(t.TempDir(), testEditor, host)
	options := workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets, Assets: []workbench.AssetRef{{Source: "a.png"}}}
	old, err := manager.open(ctx, "gallery", options)
	if err != nil {
		t.Fatal(err)
	}
	entered, gate := make(chan struct{}), make(chan struct{})
	host.focusEntered, host.focusGate = entered, gate
	finished := make(chan error, 1)
	go func() { _, err := manager.focusAsset(ctx, focusAssetInput{Name: "gallery", Index: 1}); finished <- err }()
	<-entered
	successor, err := manager.open(ctx, "gallery", options)
	if err != nil {
		t.Fatal(err)
	}
	close(gate)
	if err := <-finished; err == nil {
		t.Fatal("focus followed replacement")
	}
	if len(host.focuses) != 1 || host.focuses[0].id != old || successor == old {
		t.Fatal("focus retargeted")
	}
	if got, err := manager.liveWindow(ctx, "gallery"); err != nil || got != successor {
		t.Fatal("failed focus lost successor")
	}
}

func TestFocusAssetRejectsAWrongKindNamedWindow(t *testing.T) {
	host := &fakeHost{}
	manager := newWindowManager(t.TempDir(), testEditor, host)
	ctx := context.Background()
	if _, err := manager.open(ctx, "notes", workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatMarkdown}); err != nil {
		t.Fatal(err)
	}
	if _, err := manager.focusAsset(ctx, focusAssetInput{Name: "notes", Index: 1}); err == nil {
		t.Fatal("focused a non-gallery")
	}
	if len(host.opens) != 1 || len(host.closes) != 0 {
		t.Fatal("wrong-kind focus reopened a tab")
	}
}

func TestNamedAssetReplacementPreservesOrderAndIndependentNames(t *testing.T) {
	root := t.TempDir()
	for _, name := range []string{"a.png", "z.png"} {
		if err := os.WriteFile(filepath.Join(root, name), []byte("asset"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	host := &fakeHost{}
	manager := newWindowManager(root, testEditor, host)
	ctx := context.Background()
	if _, err := manager.openAssets(ctx, openAssetsInput{Name: "gallery", Paths: []string{"z.png", "a.png", "z.png"}}); err != nil {
		t.Fatal(err)
	}
	if _, err := manager.focusAsset(ctx, focusAssetInput{Name: "gallery", Index: 3}); err != nil {
		t.Fatal(err)
	}
	if _, err := manager.openAssets(ctx, openAssetsInput{Name: "other", Paths: []string{"z.png", "a.png"}}); err != nil {
		t.Fatal(err)
	}
	if _, err := manager.openAssets(ctx, openAssetsInput{Name: "gallery", Paths: []string{"a.png", "z.png"}}); err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(host.opens[2].Assets, []workbench.AssetRef{{Source: "a.png"}, {Source: "z.png"}}) || !reflect.DeepEqual(host.closes, []string{"window-1"}) {
		t.Fatal("replacement lost order or affected other gallery")
	}
	if names := manager.list(ctx); !reflect.DeepEqual(names, []string{"gallery", "other"}) {
		t.Fatalf("names = %v", names)
	}
	host.openErr = errors.New("socket failed")
	if _, err := manager.openAssets(ctx, openAssetsInput{Name: "gallery", Paths: []string{"a.png"}}); err == nil {
		t.Fatal("host failure accepted")
	}
	if names := manager.list(ctx); !reflect.DeepEqual(names, []string{"other"}) {
		t.Fatalf("host failure left invalid claim: %v", names)
	}
	if _, err := manager.closeWindow(ctx, windowNameInput{Name: "other"}); err != nil {
		t.Fatal(err)
	}
	if len(manager.list(ctx)) != 0 {
		t.Fatal("close left named gallery")
	}
}

func TestCompetingAssetOpensRetainTheLaterClaim(t *testing.T) {
	root := t.TempDir()
	if err := os.WriteFile(filepath.Join(root, "one.png"), []byte("asset"), 0o644); err != nil {
		t.Fatal(err)
	}
	host := &fakeHost{}
	manager := newWindowManager(root, testEditor, host)
	ctx := context.Background()
	entered, release := host.blockOpen()
	defer release()
	finished := make(chan error, 1)
	go func() {
		_, err := manager.openAssets(ctx, openAssetsInput{Paths: []string{"one.png"}})
		finished <- err
	}()
	<-entered
	if _, err := manager.openAssets(ctx, openAssetsInput{Paths: []string{"one.png", "one.png"}}); err != nil {
		t.Fatal(err)
	}
	winner, err := manager.liveWindow(ctx, "assets")
	if err != nil {
		t.Fatal(err)
	}
	release()
	if err := <-finished; err != nil {
		t.Fatal(err)
	}
	live, err := manager.liveWindow(ctx, "assets")
	if err != nil || live != winner {
		t.Fatal("earlier claim replaced later gallery")
	}
	if len(host.closes) != 1 || host.closes[0] == winner {
		t.Fatal("competing open closed winner")
	}
}

func TestTerminalReadKeepsStateOutsideTruncationAndSkipsViewport(t *testing.T) {
	failure := 3
	for _, state := range []*workbench.TerminalState{
		{Status: "running"},
		{Status: "succeeded", ExitCode: new(int)},
		{Status: "failed", ExitCode: &failure},
	} {
		t.Run(state.Status, func(t *testing.T) {
			m, host, _ := newTestManager(t)
			host.terminal = state
			host.viewportErr = errors.New("unavailable geometry")
			ctx := context.Background()
			if _, err := m.run(ctx, runCommandInput{Command: "command", Name: "result"}); err != nil {
				t.Fatal(err)
			}
			result, err := m.read(ctx, readWindowInput{Name: "result"})
			if err != nil || result.Viewport != nil || !reflect.DeepEqual(result.Terminal, state) || !strings.Contains(result.Output, "no output captured") {
				t.Fatalf("silent snapshot = %+v, %v", result, err)
			}
			if !strings.Contains(result.text(), state.Status) || !strings.Contains(result.text(), "exit_code:") || len(host.views) != 0 {
				t.Fatalf("terminal text = %q, viewport calls = %v", result.text(), host.views)
			}
			host.text = "HEAD" + strings.Repeat("x", readWindowLimit) + "TAIL"
			result, err = m.read(ctx, readWindowInput{Name: "result", Full: true})
			if err != nil || !strings.HasPrefix(result.Output, truncatedPrefix) || strings.Contains(result.Output, "HEAD") || !strings.HasSuffix(result.Output, "TAIL") {
				t.Fatalf("bounded snapshot = %+v, %v", result, err)
			}
			if !strings.HasPrefix(result.text(), "Terminal: "+state.Status) {
				t.Fatalf("truncation lost status: %q", result.text())
			}
		})
	}
}

func TestDocumentReadPreservesFetchedTextWhenViewportFails(t *testing.T) {
	m, host, _ := newTestManager(t)
	ctx := context.Background()
	if _, err := m.open(ctx, "document", workbench.WindowOptions{Kind: workbench.KindDocument, Source: "notes.md"}); err != nil {
		t.Fatal(err)
	}
	host.text = "captured document"
	host.viewportErr = errors.New("geometry unavailable")
	result, err := m.read(ctx, readWindowInput{Name: "document"})
	if err != nil || result.Terminal != nil || result.Viewport != nil || !strings.Contains(result.Output, host.text) || !strings.Contains(result.Output, viewportMeasurementUnavailable) {
		t.Fatalf("read after viewport failure = %+v, %v", result, err)
	}
	host.readErr = errors.New("content unavailable")
	if _, err := m.read(ctx, readWindowInput{Name: "document"}); !errors.Is(err, host.readErr) {
		t.Fatalf("content read failure = %v", err)
	}
	if len(host.views) != 1 {
		t.Fatalf("failed content read requested another viewport: %v", host.views)
	}
}

func TestRetainedCommandReplacementAndCloseReleaseOldResult(t *testing.T) {
	m, host, _ := newTestManager(t)
	ctx := context.Background()
	host.terminal = &workbench.TerminalState{Status: "succeeded", ExitCode: new(int)}
	for _, marker := range []string{"old-result", "new-result"} {
		if _, err := m.run(ctx, runCommandInput{Command: marker, Name: "result"}); err != nil {
			t.Fatal(err)
		}
		host.text = marker
		result, err := m.read(ctx, readWindowInput{Name: "result"})
		if err != nil || result.Output != marker || host.reads[len(host.reads)-1].id != host.ids[len(host.ids)-1] {
			t.Fatalf("retained result = %+v, %v; reads = %+v", result, err, host.reads)
		}
	}
	if !slices.Equal(host.closes, host.ids[:1]) {
		t.Fatalf("replacement kept old result: %v", host.closes)
	}
	if _, err := m.closeWindow(ctx, windowNameInput{Name: "result"}); err != nil {
		t.Fatal(err)
	}
	if _, err := m.read(ctx, readWindowInput{Name: "result"}); err == nil {
		t.Fatal("explicitly closed result remained readable")
	}
}

func TestMCPReadReturnsNullableAndZeroTerminalStateInStructuredAndTextOutput(t *testing.T) {
	failure := 3
	for _, state := range []*workbench.TerminalState{
		{Status: "running"},
		{Status: "succeeded", ExitCode: new(int)},
		{Status: "failed", ExitCode: &failure},
	} {
		t.Run(state.Status, func(t *testing.T) {
			ctx := context.Background()
			host := &fakeHost{terminal: state, viewportErr: errors.New("terminal has no viewport")}
			server := newMCPServer(t.TempDir(), testEditor, host, session.ModeRPI)
			client := mcp.NewClient(&mcp.Implementation{Name: "test", Version: "1"}, nil)
			serverTransport, clientTransport := mcp.NewInMemoryTransports()
			ss, err := server.Connect(ctx, serverTransport, nil)
			if err != nil {
				t.Fatal(err)
			}
			defer ss.Close()
			cs, err := client.Connect(ctx, clientTransport, nil)
			if err != nil {
				t.Fatal(err)
			}
			defer cs.Close()
			opened, err := cs.CallTool(ctx, &mcp.CallToolParams{Name: toolRunCommand, Arguments: runCommandInput{Command: "command", Name: "result"}})
			if err != nil || opened.IsError {
				t.Fatalf("run = %+v, %v", opened, err)
			}
			read, err := cs.CallTool(ctx, &mcp.CallToolParams{Name: toolReadWindow, Arguments: readWindowInput{Name: "result"}})
			if err != nil || read.IsError {
				t.Fatalf("read = %+v, %v", read, err)
			}
			output := structuredOutput(t, read.StructuredContent)
			terminal, ok := output["terminal"].(map[string]any)
			if !ok || terminal["status"] != state.Status {
				t.Fatalf("terminal = %#v", output)
			}
			code, exists := terminal["exit_code"]
			if !exists || (state.ExitCode == nil && code != nil) || (state.ExitCode != nil && code != float64(*state.ExitCode)) {
				t.Fatalf("exit code = %#v, want %v", terminal, state.ExitCode)
			}
			text, ok := read.Content[0].(*mcp.TextContent)
			if !ok || !strings.HasPrefix(text.Text, "Terminal: "+state.Status) || !strings.Contains(text.Text, "no output captured") {
				t.Fatalf("text response = %+v", read.Content)
			}
			wantCode := "exit_code: null"
			if state.ExitCode != nil {
				wantCode = fmt.Sprintf("exit_code: %d", *state.ExitCode)
			}
			if !strings.Contains(text.Text, wantCode) || len(host.views) != 0 {
				t.Fatalf("text = %q, viewport calls = %v", text.Text, host.views)
			}
			if _, exists := output["viewport"]; exists {
				t.Fatalf("terminal acquired viewport: %#v", output)
			}
			if body, ok := output["output"].(string); !ok || !strings.Contains(body, "no output captured") || strings.Contains(body, "Terminal:") {
				t.Fatalf("structured output body = %#v", output["output"])
			}
		})
	}
}

func TestGenericCommandCaptionsHideArgumentsAndKeepTheRegistryName(t *testing.T) {
	for _, tc := range []struct{ command, want string }{
		{"env KEY='secret value' /usr/bin/go test -token secret", "go test"},
		{"curl --header 'secret'", "curl"},
		{"go secret", "go"},
		{"TOKEN=$(echo secret value) go test", ""},
		{"sh -lc 'echo secret'", ""},
		{"env -S'printf %s https://example.invalid/SecretToken'", ""},
		{"env --chdir=/tmp/SecretToken go test", ""},
	} {
		m, host, _ := newTestManager(t)
		if _, err := m.run(t.Context(), runCommandInput{Command: tc.command}); err != nil {
			t.Fatal(err)
		}
		opts := host.opens[0]
		if opts.CommandName != tc.want || opts.Label != defaultCommandWindowName || !slices.Equal(m.list(t.Context()), []string{defaultCommandWindowName}) {
			t.Errorf("command %q has caption %q and label %q, want %q and the default name", tc.command, opts.CommandName, opts.Label, tc.want)
		}
	}
}
