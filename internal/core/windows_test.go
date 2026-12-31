package core

import (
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

	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// testWindows is a window registry over one session, which w.shown() answers
// with and every open takes as owner.
func testWindows(t *testing.T) (*Windows, *fakeClient) {
	t.Helper()
	r := newFakeClient()
	w := newWindows(emitFunc(r.Emit), testRegistry(t, t.TempDir()))
	t.Cleanup(w.stopAll)
	return w, r
}

func TestOpenTerminalWindowRegistersATabWithoutOpeningARendererWindow(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind:    workbench.KindTerminal,
		Label:   "dev",
		Icon:    workbench.IconCommand,
		Cwd:     t.TempDir(),
		Command: []string{"/bin/cat"},
		Select:  true,
	})
	if err != nil {
		t.Fatal(err)
	}
	if !w.exists(id) || len(w.list()) != 1 {
		t.Fatalf("registry = %v after one open", w.list())
	}
	if tabs := w.surfaces(w.shown()).Tabs; len(tabs) != 1 || tabs[0].ID != id || tabs[0].Label != "dev" || tabs[0].Icon != workbench.IconCommand {
		t.Fatalf("tabs = %+v, want the opened terminal", tabs)
	}
	if got := w.Surfaces(w.shown().Slug()).Selected; got != id {
		t.Fatalf("selected = %q, want the agent terminal %q", got, id)
	}
}

func TestSelectionAndProcessStatusEmitWithoutPersisting(t *testing.T) {
	t.Parallel()
	reg := testRegistry(t, t.TempDir())
	owner := reg.Current()
	emissions := 0
	var latest Surfaces
	w := newWindows(emitFunc(func(event string, payload any) {
		if event == windowsName {
			emissions++
			latest = payload.(Surfaces)
		}
	}),

		reg)

	id, err := w.openWindow(owner, workbench.WindowOptions{
		Kind: workbench.KindTerminal, Label: "dev", Command: []string{"/bin/cat"},
	})
	if err != nil {
		t.Fatal(err)
	}
	if emissions != 1 {
		t.Fatalf("open emitted %d times, want one", emissions)
	}
	if err := w.Select(owner.Slug(), id); err != nil {
		t.Fatal(err)
	}
	if emissions != 2 {
		t.Fatalf("selection emitted %d times, want one more", emissions)
	}

	w.terminals.exited(id, processExit{code: 7})
	if emissions != 3 || len(latest.Tabs) != 1 || latest.Tabs[0].Status != tabStatusFailed {
		t.Fatalf("failed exit emitted %d times with payload %+v", emissions, latest)
	}
	if err := w.Close(id); err != nil {
		t.Fatal(err)
	}
	if emissions != 4 || len(latest.Tabs) != 0 {
		t.Fatalf("close emitted %d times with payload %+v", emissions, latest)
	}
}

func TestAgentWindowSelectionFollowsItsOptions(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name string
		opts workbench.WindowOptions
	}{
		{name: "terminal", opts: workbench.WindowOptions{
			Kind: workbench.KindTerminal, Label: "dev", Cwd: t.TempDir(), Command: []string{"/bin/cat"},
		}},
		{name: "document", opts: workbench.WindowOptions{
			Kind: workbench.KindDocument, Label: "P006", Source: "thoughts/shared/plans/P006.md",
			Content: "# P006\n", Format: workbench.FormatMarkdown,
		}},
		{name: "attention", opts: workbench.WindowOptions{
			Kind: workbench.KindDocument, Label: "qrouton", Content: "build finished", Attention: true,
		}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w, _ := testWindows(t)
			if _, err := w.openStructural(w.shown(), workbench.WindowOptions{
				Kind: workbench.KindTerminal, Label: "shell", Cwd: t.TempDir(), Command: []string{"/bin/cat"},
			}); err != nil {
				t.Fatal(err)
			}
			if got := w.Surfaces(w.shown().Slug()).Selected; got != "" {
				t.Fatalf("structural shell selected %q", got)
			}
			baseline, err := w.openStructural(w.shown(), workbench.WindowOptions{
				Kind: workbench.KindTerminal, Label: "selected", Cwd: t.TempDir(), Command: []string{"/bin/cat"},
			})
			if err != nil {
				t.Fatal(err)
			}
			if err := w.Select(w.shown().Slug(), baseline); err != nil {
				t.Fatal(err)
			}
			if _, err := w.openWindow(w.shown(), tc.opts); err != nil {
				t.Fatal(err)
			}
			if got := w.Surfaces(w.shown().Slug()).Selected; got != baseline {
				t.Fatalf("selected = %q, want baseline %q", got, baseline)
			}
			tc.opts.Select = true
			selected, err := w.openWindow(w.shown(), tc.opts)
			if err != nil {
				t.Fatal(err)
			}
			if got := w.Surfaces(w.shown().Slug()).Selected; got != selected {
				t.Fatalf("selected = %q, want opted-in agent window %q", got, selected)
			}
		})
	}
}

func TestOpenRejectsATerminalWindowWithNoCommand(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	if _, err := w.openWindow(w.shown(), workbench.WindowOptions{Kind: workbench.KindTerminal, Label: "empty"}); err != ErrNoWindowCommand {
		t.Fatalf("open error = %v, want ErrNoWindowCommand", err)
	}
}

// A document has no command to run, so starting one would index an empty argv
// and take the whole workbench with it. Document tabs never attach.
func TestStartRefusesADocumentWindow(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)

	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindDocument, Label: "qrouton", Content: "build finished",
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := attachTab(w, nil, id, 80, 24); err != ErrNotATerminal {
		t.Fatalf("Attach on a document returned %v, want ErrNotATerminal", err)
	}
	if !w.exists(id) {
		t.Fatal("the refusal took the document with it")
	}
}

func TestDocumentWindowServesItsTextToThePageAndToTheAgent(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindDocument, Label: "diff", Content: "diff --git a/x b/x",
	})
	if err != nil {
		t.Fatal(err)
	}
	page, err := w.Content(id)
	if err != nil || page.Text != "diff --git a/x b/x" {
		t.Fatalf("Content = %+v, %v", page, err)
	}
	agent, err := w.readWindow(id, false)
	if err != nil || agent.Terminal != nil || agent.Text != "diff --git a/x b/x" {
		t.Fatalf("read = %q, %v", agent.Text, err)
	}
}

// The page styles a diff by line prefix, so it has to be told it holds one —
// a document that merely quotes a diff must not be painted as one.
func TestADocumentWindowCarriesItsFormatToThePageAndNotToTheAgent(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindDocument, Label: "diff",
		Content: "@@ -1 +1 @@\n-old\n+new", Format: workbench.FormatDiff,
	})
	if err != nil {
		t.Fatal(err)
	}
	page, err := w.Content(id)
	if err != nil {
		t.Fatal(err)
	}
	if page.Format != string(workbench.FormatDiff) {
		t.Fatalf("Content format = %q, want %q", page.Format, workbench.FormatDiff)
	}
	agent, err := w.readWindow(id, true)
	if err != nil {
		t.Fatal(err)
	}
	if agent.Text != "@@ -1 +1 @@\n-old\n+new" {
		t.Fatalf("the agent was given something other than the diff text: %q", agent.Text)
	}

	plain, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindDocument, Label: "qrouton", Content: "build finished",
	})
	if err != nil {
		t.Fatal(err)
	}
	if page, err := w.Content(plain); err != nil || page.Format != "" || page.Source != "" {
		t.Fatalf("a plain document declared format %q from %q", page.Format, page.Source)
	}
}

// A pane draws the path its document came from, and only the registry knows the
// window it is drawing.
func TestContentReportsTheSessionFileTheDocumentCameFrom(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	const source = "thoughts/shared/plans/P007-2026-08-11-document-panes.md"
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindDocument, Label: "P007", Source: source, Content: "# Document panes",
		Deck: true, Format: workbench.FormatMarkdown,
	})
	if err != nil {
		t.Fatal(err)
	}
	page, err := w.Content(id)
	if err != nil {
		t.Fatal(err)
	}
	if page.Source != source {
		t.Fatalf("Content source = %q, want %q", page.Source, source)
	}
	if tab := w.surfaces(w.shown()).Tabs[0]; tab.Source != source || !tab.Deck || tab.Format != workbench.FormatMarkdown {
		t.Fatalf("document tab lost identity: %+v", tab)
	}
	wantPath := filepath.Join(w.shown().Root(), source)
	if page.Path != wantPath || page.Kind != "PLAN" {
		t.Fatalf("Content path/kind = %q/%q, want %q/PLAN", page.Path, page.Kind, wantPath)
	}
}

func TestContentCarriesAnAuditsChosenTells(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	for _, tc := range []struct {
		name, source, content string
		want                  []string
	}{
		{"chosen", "thoughts/shared/audits/A1-tells.md", "---\ntells: [homegrown, dead]\n---\n# Tells\n", []string{status.AuditHeadingDead, status.AuditHeadingHomegrown}},
		{"no key", "thoughts/shared/audits/A2-tells.md", "# Tells\n", []string{status.AuditHeadingDuplicated, status.AuditHeadingDead, status.AuditHeadingHomegrown}},
		{"not an audit", "thoughts/shared/specs/S1-tells.md", "---\ntells: [dead]\n---\n# Tells\n", nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			id, err := w.openWindow(w.shown(), workbench.WindowOptions{
				Kind: workbench.KindDocument, Label: "tells", Source: tc.source, Content: tc.content,
			})
			if err != nil {
				t.Fatal(err)
			}
			page, err := w.Content(id)
			if err != nil {
				t.Fatal(err)
			}
			if !slices.Equal(page.Tells, tc.want) {
				t.Fatalf("Content tells = %q, want %q", page.Tells, tc.want)
			}
		})
	}
}

// Catches the page missing what the daemon read, or another kind gaining it.
func TestContentCarriesAnAuditsSectionsFieldsAndProblems(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	const content = "---\nsections: [Dashboard, Menus]\nfields: [Expected]\n---\n## Dashboard\n"
	for _, tc := range []struct {
		name, source string
		bySection    bool
		fields       []string
		problems     []string
	}{
		{"audit", "thoughts/shared/audits/A1-screens.md", true, []string{"Expected"}, []string{`No heading is called "Menus".`}},
		{"spec", "thoughts/shared/specs/S1-screens.md", false, nil, nil},
	} {
		t.Run(tc.name, func(t *testing.T) {
			id, err := w.openWindow(w.shown(), workbench.WindowOptions{
				Kind: workbench.KindDocument, Label: "screens", Source: tc.source, Content: content,
			})
			if err != nil {
				t.Fatal(err)
			}
			page, err := w.Content(id)
			if err != nil {
				t.Fatal(err)
			}
			if page.BySection != tc.bySection || !slices.Equal(page.Fields, tc.fields) || !slices.Equal(page.Problems, tc.problems) {
				t.Fatalf("Content = %v, %q, %q, want %v, %q, %q", page.BySection, page.Fields, page.Problems, tc.bySection, tc.fields, tc.problems)
			}
		})
	}
}

// The pane scrolls to the lines the agent aimed it at and marks them, so the
// span has to reach the page. A window nobody aimed reports no lines at all,
// which is how the page knows to stay at the top.
func TestContentCarriesTheMarkedLinesToThePage(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	for _, tc := range []struct {
		name       string
		span       workbench.LineSpan
		line, want int
	}{
		{name: "a range", span: workbench.LineSpan{Line: 12, Through: 18}, line: 12, want: 18},
		{name: "one line", span: workbench.LineSpan{Line: 12}, line: 12, want: 12},
		{name: "none"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			id, err := w.openWindow(w.shown(), workbench.WindowOptions{
				Kind: workbench.KindDocument, Label: "P007", Content: "# Plan", Span: tc.span,
			})
			if err != nil {
				t.Fatal(err)
			}
			page, err := w.Content(id)
			if err != nil {
				t.Fatal(err)
			}
			if page.Line != tc.line || page.To != tc.want {
				t.Fatalf("Content lines = %d to %d, want %d to %d", page.Line, page.To, tc.line, tc.want)
			}
		})
	}
}

func TestMarkdownViewportStartsUnavailableAndAcceptsOnlyNewValidReports(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindDocument, Format: workbench.FormatMarkdown,
		Source: "thoughts/shared/plans/P1.md", Content: "# Plan\n",
	})
	if err != nil {
		t.Fatal(err)
	}
	page, err := w.Content(id)
	if err != nil || page.ViewportEpoch == 0 {
		t.Fatalf("Content viewport epoch = %d, %v", page.ViewportEpoch, err)
	}
	epoch := page.ViewportEpoch
	view, err := w.viewport(w.shown(), id)
	if err != nil || view == nil || view.Available || view.Selected || view.Intervals == nil {
		t.Fatalf("initial viewport = %+v, %v", view, err)
	}
	if err := w.ReportViewport(id, ViewportReport{
		Epoch: epoch, Seq: 2, Available: true, Selected: true,
		Intervals: []workbench.LineInterval{{Line: 9, To: 10}, {Line: 3, To: 5}, {Line: 6, To: 8}},
	}); err != nil {
		t.Fatal(err)
	}
	view, err = w.viewport(w.shown(), id)
	if err != nil || view.Source != "thoughts/shared/plans/P1.md" || len(view.Intervals) != 1 ||
		view.Intervals[0] != (workbench.LineInterval{Line: 3, To: 10}) {
		t.Fatalf("measured viewport = %+v, %v", view, err)
	}
	if err := w.ReportViewport(id, ViewportReport{Epoch: epoch, Seq: 1}); err != nil {
		t.Fatal(err)
	}
	if stale, _ := w.viewport(w.shown(), id); !stale.Available || len(stale.Intervals) != 1 {
		t.Fatalf("stale report replaced viewport: %+v", stale)
	}
	if err := w.ReportViewport(id, ViewportReport{
		Epoch: epoch, Seq: 3, Available: true, Selected: true,
		Intervals: []workbench.LineInterval{{Line: 8, To: 7}},
	}); !errors.Is(err, ErrInvalidViewport) {
		t.Fatalf("invalid report error = %v", err)
	}
	if after, _ := w.viewport(w.shown(), id); !after.Available || len(after.Intervals) != 1 {
		t.Fatalf("invalid report replaced viewport: %+v", after)
	}
	if err := w.ReportViewport(id, ViewportReport{Epoch: epoch, Seq: 4, Selected: false, Available: true,
		Intervals: []workbench.LineInterval{{Line: 3, To: 5}}}); err != nil {
		t.Fatal(err)
	}
	if inactive, _ := w.viewport(w.shown(), id); inactive.Available || inactive.Selected || len(inactive.Intervals) != 0 || inactive.Intervals == nil {
		t.Fatalf("inactive viewport = %+v", inactive)
	}

	reloaded, err := w.Content(id)
	if err != nil || reloaded.ViewportEpoch <= epoch {
		t.Fatalf("reloaded viewport epoch = %d after %d, %v", reloaded.ViewportEpoch, epoch, err)
	}
	if reset, _ := w.viewport(w.shown(), id); reset.Available || reset.Selected || reset.Intervals == nil {
		t.Fatalf("reload did not reset viewport: %+v", reset)
	}
	if err := w.ReportViewport(id, ViewportReport{
		Epoch: epoch, Seq: 99, Available: true, Selected: true,
		Intervals: []workbench.LineInterval{{Line: 30, To: 30}},
	}); err != nil {
		t.Fatal(err)
	}
	if stale, _ := w.viewport(w.shown(), id); stale.Available || stale.Selected || len(stale.Intervals) != 0 {
		t.Fatalf("pre-reload report replaced viewport: %+v", stale)
	}
	if err := w.ReportViewport(id, ViewportReport{
		Epoch: reloaded.ViewportEpoch, Seq: 1, Available: true, Selected: true,
		Intervals: []workbench.LineInterval{{Line: 12, To: 14}},
	}); err != nil {
		t.Fatal(err)
	}
	if current, _ := w.viewport(w.shown(), id); !current.Available || !current.Selected ||
		len(current.Intervals) != 1 || current.Intervals[0] != (workbench.LineInterval{Line: 12, To: 14}) {
		t.Fatalf("post-reload report = %+v", current)
	}
}

func TestViewportIsMarkdownOnlyAndOwnerScoped(t *testing.T) {
	t.Parallel()
	r := newFakeClient()
	reg := newSessions()
	alpha := reg.add(filepath.Join(t.TempDir(), "alpha"), nil, nil)
	beta := reg.add(filepath.Join(t.TempDir(), "beta"), nil, nil)
	w := newWindows(emitFunc(r.Emit), reg)
	t.Cleanup(w.stopAll)
	terminal, err := w.openStructural(alpha, workbench.WindowOptions{
		Kind: workbench.KindTerminal, Cwd: t.TempDir(), Command: []string{"/bin/cat"},
	})
	if err != nil {
		t.Fatal(err)
	}
	if view, err := w.viewport(alpha, terminal); err != nil || view != nil {
		t.Fatalf("terminal viewport = %+v, %v", view, err)
	}
	markdown, err := w.openWindow(alpha, workbench.WindowOptions{
		Kind: workbench.KindDocument, Format: workbench.FormatMarkdown, Source: "plan.md",
	})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := w.viewport(beta, markdown); err == nil {
		t.Fatal("another session inspected the Markdown viewport")
	}
	if err := w.ReportViewport(terminal, ViewportReport{Seq: 1}); !errors.Is(err, ErrNoViewport) {
		t.Fatalf("terminal report error = %v", err)
	}
	w.discard(markdown)
	if _, err := w.viewport(alpha, markdown); err == nil {
		t.Fatal("discarded viewport remained readable")
	}
}

func TestAnAttentionWindowReportsWaitingAndRemainsUntilClosed(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)

	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindDocument, Label: "qrouton", Content: "build finished",
		Attention: true,
	})
	if err != nil {
		t.Fatal(err)
	}
	if got := w.surfaces(w.shown()).Tabs[0].Status; got != tabStatusWaiting {
		t.Fatalf("an attention tab reports %q, want waiting", got)
	}
	if !w.exists(id) {
		t.Fatal("an attention tab closed without being dismissed")
	}
	if err := w.Close(id); err != nil {
		t.Fatal(err)
	}
	if w.exists(id) {
		t.Fatal("the attention tab survived being closed")
	}
}

func TestCloseOnExitTerminalClosesOnSuccessAndRetainsFailure(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name    string
		command []string
		gone    bool
	}{
		{"clean exit", []string{"/bin/sh", "-c", "exit 0"}, true},
		{"failure", []string{"/bin/sh", "-c", "exit 3"}, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w, r := testWindows(t)
			id, err := w.openWindow(w.shown(), workbench.WindowOptions{
				Kind: workbench.KindTerminal, Label: tc.name, Cwd: t.TempDir(),
				Command: tc.command, CloseOnExit: true,
			})
			if err != nil {
				t.Fatal(err)
			}
			if err := attachTab(w, nil, id, 80, 24); err != nil {
				t.Fatal(err)
			}
			if tc.gone {
				waitFor(t, "the window to close itself", func() bool { return !w.exists(id) })
				return
			}
			waitFor(t, "the exit to be reported", func() bool {
				r.mu.Lock()
				defer r.mu.Unlock()
				_, reported := r.events[windowExitName+id]
				return reported
			})
			if !w.exists(id) {
				t.Fatal("a failed command's window closed, taking its error with it")
			}
		})
	}
}

func TestStartingAnExistingTerminalReplaysItsRetainedOutput(t *testing.T) {
	t.Parallel()
	w, renderer := testWindows(t)
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindTerminal, Label: "shell", Cwd: t.TempDir(), Command: []string{"/bin/cat"},
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := attachTab(w, renderer, id, 80, 24); err != nil {
		t.Fatal(err)
	}
	window, _ := w.window(id)
	terminal, _ := window.terminal()
	pid := ptyPid(terminal.process)
	if err := w.Write(id, []byte("two-line prompt\n")); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the prompt to reach retained output", func() bool {
		text, _ := w.readWindow(id, true)
		return strings.Contains(text.Text, "two-line prompt")
	})

	if err := attachTab(w, renderer, id, 120, 36); err != nil {
		t.Fatal(err)
	}
	if ptyPid(terminal.process) != pid {
		t.Fatal("remounting a terminal forked another shell")
	}
	cols, rows, err := ptySize(terminal.process)
	if err != nil || cols != 120 || rows != 36 {
		t.Fatalf("remounted PTY size = %dx%d, %v, want 120x36", cols, rows, err)
	}
	renderer.mu.Lock()
	replay, ok := renderer.events[windowDataName+id].(Output)
	renderer.mu.Unlock()
	if !ok || !replay.Replay || replay.First {
		t.Fatalf("remount event = %#v, want a retained replay not marked first", replay)
	}
	if !strings.Contains(string(replay.Data), "two-line prompt") {
		t.Fatalf("replayed output = %q", replay.Data)
	}
}

// The agent reads text, not a terminal: escape sequences go, and a line
// rewritten by a carriage return reads as what it ended up saying.
// Catches a terminal tab built with the wrong ring, such as the agent's short
// exit tail, which would cut a tab's scrollback to a few screens.
func TestATerminalTabKeeps256KiBOfScrollback(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindTerminal, Label: "flood", Cwd: t.TempDir(),
		Command: []string{"/bin/sh", "-c", "head -c 300000 /dev/zero | tr '\\0' x; printf END; exec cat"},
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := attachTab(w, nil, id, 80, 24); err != nil {
		t.Fatal(err)
	}
	var text string
	waitFor(t, "the flood to finish", func() bool {
		read, _ := w.readWindow(id, true)
		text = read.Text
		return strings.HasSuffix(text, "END")
	})
	if len(text) != 256*1024 {
		t.Fatalf("the tab kept %d bytes of scrollback, want 256 KiB", len(text))
	}
}

func TestReadStripsEscapesAndCollapsesCarriageReturns(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindTerminal, Label: "output", Cwd: t.TempDir(),
		Command: []string{"/bin/sh", "-c", `printf 'a\033[31mred\033[0m\nprogress\rdone\n'`},
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := attachTab(w, nil, id, 80, 24); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the command's output", func() bool {
		text, _ := w.readWindow(id, true)
		return strings.Contains(text.Text, "done")
	})
	text, err := w.readWindow(id, true)
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(text.Text, "\x1b") || strings.Contains(text.Text, "31m") {
		t.Fatalf("read output still carries escape sequences: %q", text.Text)
	}
	if !strings.Contains(text.Text, "ared") {
		t.Fatalf("read output lost the coloured text: %q", text.Text)
	}
	if strings.Contains(text.Text, "progress") {
		t.Fatalf("a line rewritten by a carriage return kept both versions: %q", text.Text)
	}
}

func TestCloseWindowRejectsAnUnknownID(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	if err := w.Close("window-99"); err == nil {
		t.Fatal("closed a window that was never open")
	}
}

func TestClosingTheSelectedWindowFallsBackToTheOldestRemainingTab(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	var ids []string
	for range 3 {
		id, err := w.openStructural(owner, workbench.WindowOptions{
			Kind: workbench.KindDocument, Label: "document",
		})
		if err != nil {
			t.Fatal(err)
		}
		ids = append(ids, id)
	}
	if err := w.Select(owner.Slug(), ids[2]); err != nil {
		t.Fatal(err)
	}
	done := make(chan error, 1)
	go func() { done <- w.Close(ids[2]) }()
	select {
	case err := <-done:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(time.Second):
		t.Fatal("closing the selected tab deadlocked")
	}
	if got := w.Surfaces(owner.Slug()).Selected; got != ids[0] {
		t.Fatalf("selected = %q, want oldest remaining %q", got, ids[0])
	}
	if err := w.Close(ids[0]); err != nil {
		t.Fatal(err)
	}
	if got := w.Surfaces(owner.Slug()).Selected; got != ids[1] {
		t.Fatalf("selected = %q, want last remaining %q", got, ids[1])
	}
	if err := w.Close(ids[1]); err != nil {
		t.Fatal(err)
	}
	if got := w.Surfaces(owner.Slug()).Selected; got != "" {
		t.Fatalf("empty tab strip selected %q", got)
	}
}

// Closing the conversation ends the session, so nothing an agent opened may
// outlive it.
func TestStopAllTearsDownEveryWindow(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	for range 3 {
		if _, err := w.openWindow(w.shown(), workbench.WindowOptions{
			Kind: workbench.KindTerminal, Label: "dev", Cwd: t.TempDir(), Command: []string{"/bin/cat"},
		}); err != nil {
			t.Fatal(err)
		}
	}
	w.stopAll()
	if got := w.list(); len(got) != 0 {
		t.Fatalf("windows survived the session: %v", got)
	}
}

// A tab reports the state of its process, which is what AGENTS.md requires
// before a tab may stand in for a window.
func TestATabReportsItsProcessWithoutBeingFocused(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)

	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindTerminal, Label: "go test", Cwd: t.TempDir(),
		Command: []string{"/bin/sh", "-c", "exit 3"},
	})
	if err != nil {
		t.Fatal(err)
	}
	if got := w.surfaces(w.shown()).Tabs[0].Status; got != tabStatusRunning {
		t.Fatalf("a fresh tab reports %q, want running", got)
	}
	if err := attachTab(w, nil, id, 80, 24); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the failure to reach the tab", func() bool {
		tabs := w.surfaces(w.shown()).Tabs
		return len(tabs) == 1 && tabs[0].Status == tabStatusFailed
	})
}

// A page asks for its own session's windows by slug, and drawing another
// session's tabs is drawing work the user cannot reach from that window.
func TestSurfacesAnswersEachSessionWithItsOwnWindows(t *testing.T) {
	t.Parallel()
	r := newFakeClient()
	reg := newSessions()
	alpha := reg.add(filepath.Join(t.TempDir(), "alpha"), nil, nil)
	beta := reg.add(filepath.Join(t.TempDir(), "beta"), nil, nil)
	reg.reveal(alpha)
	w := newWindows(emitFunc(r.Emit), reg)
	t.Cleanup(w.stopAll)

	for _, tc := range []struct {
		owner *SessionState
		label string
	}{{alpha, "alpha dev"}, {beta, "beta dev"}} {
		if _, err := w.openWindow(tc.owner, workbench.WindowOptions{
			Kind: workbench.KindTerminal, Label: tc.label, Cwd: t.TempDir(), Command: []string{"/bin/cat"}, Select: true,
		}); err != nil {
			t.Fatal(err)
		}
	}

	for _, tc := range []struct {
		slug  string
		label string
	}{{"alpha", "alpha dev"}, {"beta", "beta dev"}} {
		drawn := w.Surfaces(tc.slug)
		if drawn.Session != tc.slug {
			t.Fatalf("surfaces for %q name session %q", tc.slug, drawn.Session)
		}
		if len(drawn.Tabs) != 1 || drawn.Tabs[0].Label != tc.label {
			t.Fatalf("%q sees %+v, want only its own %q", tc.slug, drawn.Tabs, tc.label)
		}
		if drawn.Selected != drawn.Tabs[0].ID {
			t.Fatalf("%q restored selected %q, want %q", tc.slug, drawn.Selected, drawn.Tabs[0].ID)
		}
	}
	alphaID := w.Surfaces("alpha").Tabs[0].ID
	if err := w.Select("beta", alphaID); err == nil {
		t.Fatal("beta selected alpha's tab")
	}
	if err := w.Select("missing", alphaID); err == nil {
		t.Fatal("an unknown session selected a tab")
	}
}

// tabIDs is a session's tabs in strip order.
func tabIDs(w *Windows, slug string) []string {
	tabs := w.Surfaces(slug).Tabs
	ids := make([]string, len(tabs))
	for i, tab := range tabs {
		ids[i] = tab.ID
	}
	return ids
}

func openDocuments(t *testing.T, w *Windows, owner *SessionState, n int) []string {
	t.Helper()
	ids := make([]string, n)
	for i := range n {
		id, err := w.openStructural(owner, workbench.WindowOptions{
			Kind: workbench.KindDocument, Label: "document",
		})
		if err != nil {
			t.Fatal(err)
		}
		ids[i] = id
	}
	return ids
}

func TestReorderingATabMovesItRightwardsOrLeftwardsInTheWholeOrder(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	ids := openDocuments(t, w, owner, 4)

	if err := w.Reorder(owner.Slug(), ids[0], 2); err != nil {
		t.Fatal(err)
	}
	if got, want := tabIDs(w, owner.Slug()), []string{ids[1], ids[2], ids[0], ids[3]}; !slices.Equal(got, want) {
		t.Fatalf("order after moving rightwards = %v, want %v", got, want)
	}

	if err := w.Reorder(owner.Slug(), ids[3], 0); err != nil {
		t.Fatal(err)
	}
	if got, want := tabIDs(w, owner.Slug()), []string{ids[3], ids[1], ids[2], ids[0]}; !slices.Equal(got, want) {
		t.Fatalf("order after moving leftwards = %v, want %v", got, want)
	}
}

func TestATabOpenedAfterAReorderStillLandsAtTheRightHandEnd(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	ids := openDocuments(t, w, owner, 3)

	if err := w.Reorder(owner.Slug(), ids[2], 0); err != nil {
		t.Fatal(err)
	}
	next := openDocuments(t, w, owner, 1)[0]

	if got, want := tabIDs(w, owner.Slug()), []string{ids[2], ids[0], ids[1], next}; !slices.Equal(got, want) {
		t.Fatalf("order after opening a tab post-reorder = %v, want %v", got, want)
	}
}

func TestReorderClampsAnOutOfRangeIndexRatherThanErroringOrPanicking(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	ids := openDocuments(t, w, owner, 3)

	if err := w.Reorder(owner.Slug(), ids[0], 100); err != nil {
		t.Fatal(err)
	}
	if got, want := tabIDs(w, owner.Slug()), []string{ids[1], ids[2], ids[0]}; !slices.Equal(got, want) {
		t.Fatalf("order after clamping a high index = %v, want %v", got, want)
	}

	if err := w.Reorder(owner.Slug(), ids[0], -5); err != nil {
		t.Fatal(err)
	}
	if got, want := tabIDs(w, owner.Slug()), []string{ids[0], ids[1], ids[2]}; !slices.Equal(got, want) {
		t.Fatalf("order after clamping a negative index = %v, want %v", got, want)
	}
}

func TestReorderRefusesAnUnknownSessionOrAWindowFromAnotherOne(t *testing.T) {
	t.Parallel()
	r := newFakeClient()
	reg := newSessions()
	alpha := reg.add(filepath.Join(t.TempDir(), "alpha"), nil, nil)
	beta := reg.add(filepath.Join(t.TempDir(), "beta"), nil, nil)
	reg.reveal(alpha)
	w := newWindows(emitFunc(r.Emit), reg)
	t.Cleanup(w.stopAll)

	alphaID := openDocuments(t, w, alpha, 1)[0]
	openDocuments(t, w, beta, 1)

	if err := w.Reorder("missing", alphaID, 0); err == nil {
		t.Fatal("an unknown session reordered a tab")
	}
	if err := w.Reorder("beta", alphaID, 0); err == nil {
		t.Fatal("beta reordered alpha's tab")
	}
}

func TestReorderEmitsSurfacesUnlessTheMoveIsANoOp(t *testing.T) {
	t.Parallel()
	reg := testRegistry(t, t.TempDir())
	owner := reg.Current()
	emissions := 0
	w := newWindows(emitFunc(func(event string, _ any) {
		if event == windowsName {
			emissions++
		}
	}),

		reg)

	t.Cleanup(w.stopAll)
	ids := openDocuments(t, w, owner, 2)
	emissions = 0

	if err := w.Reorder(owner.Slug(), ids[0], 1); err != nil {
		t.Fatal(err)
	}
	if emissions != 1 {
		t.Fatalf("reorder emitted %d times, want one", emissions)
	}

	if err := w.Reorder(owner.Slug(), ids[0], 1); err != nil {
		t.Fatal(err)
	}
	if emissions != 1 {
		t.Fatal("a no-op reorder emitted surfaces")
	}
}

func TestClosingTheSelectedTabAfterAReorderFallsBackToTheLeftmostRemainingTab(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	ids := openDocuments(t, w, owner, 3)

	// Move the newest tab to the front, so leftmost and oldest-opened disagree.
	if err := w.Reorder(owner.Slug(), ids[2], 0); err != nil {
		t.Fatal(err)
	}
	if err := w.Select(owner.Slug(), ids[1]); err != nil {
		t.Fatal(err)
	}
	if err := w.Close(ids[1]); err != nil {
		t.Fatal(err)
	}
	if got := w.Surfaces(owner.Slug()).Selected; got != ids[2] {
		t.Fatalf("selected = %q, want leftmost remaining %q", got, ids[2])
	}
}

// Both payloads reach every session's page, so each has to say which session it
// is about before the page can decide whether it is being spoken to.
func TestTheWindowPayloadsNameTheirSession(t *testing.T) {
	t.Parallel()
	w, r := testWindows(t)
	owner := w.shown()

	id, err := w.openWindow(owner, workbench.WindowOptions{
		Kind: workbench.KindDocument, Label: "P006", Source: "thoughts/shared/plans/P006.md", Content: "# P006\n", Select: true,
	})
	if err != nil {
		t.Fatal(err)
	}

	r.mu.Lock()
	defer r.mu.Unlock()
	opened, ok := r.events[windowsName].(Surfaces)
	if !ok {
		t.Fatalf("no open payload reached the page: %v", r.events)
	}
	if opened.Session != owner.Slug() {
		t.Fatalf("the open payload names session %q, want %q", opened.Session, owner.Slug())
	}
	if opened.Selected != id {
		t.Fatalf("the complete payload selects %q, want %q", opened.Selected, id)
	}
}

type emittedDiagram struct {
	event string
	drawn RenderedDiagram
}

// diagramDocument opens a Markdown window over text and hands back the stream
// of diagrams the renderer emits for it.
func diagramDocument(t *testing.T, text string) (*Windows, string, <-chan emittedDiagram) {
	t.Helper()
	emitted := make(chan emittedDiagram, 8)
	w := newWindows(emitFunc(func(event string, payload any) {
		if drawn, ok := payload.(RenderedDiagram); ok {
			emitted <- emittedDiagram{event: event, drawn: drawn}
		}
	}),

		testRegistry(t, t.TempDir()))

	t.Cleanup(w.stopAll)
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindDocument, Label: "notes", Format: workbench.FormatMarkdown,
		Source: "thoughts/notes.md", Content: text,
	})
	if err != nil {
		t.Fatal(err)
	}
	return w, id, emitted
}

func waitForDiagram(t *testing.T, emitted <-chan emittedDiagram) emittedDiagram {
	t.Helper()
	select {
	case out := <-emitted:
		return out
	case <-time.After(30 * time.Second):
		t.Fatal("nothing was emitted for the queued diagram")
		return emittedDiagram{}
	}
}

func TestRenderDiagramsQueuesAMissAndAnswersACacheHitInPlace(t *testing.T) {
	t.Parallel()
	w, id, emitted := diagramDocument(t, "# Notes\n\n```d2\na -> b\n```\n")

	found, err := w.RenderDiagrams(id, 42)
	if err != nil {
		t.Fatal(err)
	}
	if len(found) != 1 || found[0].Request != 42 || found[0].Line != 3 || found[0].SVG != "" {
		t.Fatalf("found = %+v, want the fence on line 3 with nothing rendered yet", found)
	}

	out := waitForDiagram(t, emitted)
	if out.event != windowDiagramName+id {
		t.Errorf("event = %q, want %q", out.event, windowDiagramName+id)
	}
	if out.drawn.Request != 42 || out.drawn.Line != 3 || out.drawn.Error != "" || !strings.HasPrefix(out.drawn.SVG, "<svg") {
		t.Fatalf("emitted %+v, want the drawn diagram for line 3", out.drawn)
	}

	again, err := w.RenderDiagrams(id, 42)
	if err != nil {
		t.Fatal(err)
	}
	if len(again) != 1 || again[0].Request != 42 || again[0].SVG != out.drawn.SVG {
		t.Fatalf("again = %d fences, the first without the cached SVG", len(again))
	}
	select {
	case queued := <-emitted:
		t.Fatalf("a cached diagram was queued again: %+v", queued.drawn)
	case <-time.After(100 * time.Millisecond):
	}
}

func TestARefusedDiagramEmitsItsReasonRatherThanNothing(t *testing.T) {
	t.Parallel()
	w, id, emitted := diagramDocument(t, "```d2\nc: {\n```\n")

	found, err := w.RenderDiagrams(id, 42)
	if err != nil {
		t.Fatal(err)
	}
	if len(found) != 1 || found[0].Line != 1 {
		t.Fatalf("found = %+v, want the fence on line 1", found)
	}

	out := waitForDiagram(t, emitted)
	if out.drawn.Line != 1 || out.drawn.SVG != "" || out.drawn.Error == "" {
		t.Fatalf("emitted %+v, want the reason the fence was refused", out.drawn)
	}
}

func TestRenderDiagramsHasNothingToSayAboutOtherWindows(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	for name, opts := range map[string]workbench.WindowOptions{
		"a terminal": {
			Kind: workbench.KindTerminal, Label: "dev", Cwd: t.TempDir(), Command: []string{"/bin/cat"},
		},
		"a plain document": {
			Kind: workbench.KindDocument, Label: "qrouton", Content: "```d2\na -> b\n```\n",
		},
	} {
		t.Run(name, func(t *testing.T) {
			id, err := w.openWindow(w.shown(), opts)
			if err != nil {
				t.Fatal(err)
			}
			found, err := w.RenderDiagrams(id, 42)
			if err != nil || len(found) != 0 {
				t.Fatalf("RenderDiagrams = %+v, %v; want nothing and no error", found, err)
			}
		})
	}
	if _, err := w.RenderDiagrams("window-404", 42); err == nil {
		t.Fatal("an unknown window rendered diagrams")
	}
}

// A document tab follows its file, so a plan whose checkboxes move under an
// open pane redraws without the user reopening it.
func TestRescanPushesChangedDocumentsAndLeavesTheViewportAlone(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	reg := testRegistry(t, root)
	var mu sync.Mutex
	pushed := map[string]Document{}
	w := newWindows(emitFunc(func(event string, payload any) {
		name, ok := strings.CutPrefix(event, windowContentName)
		if !ok {
			return
		}
		mu.Lock()
		defer mu.Unlock()
		pushed[name] = payload.(Document)
	}),

		reg)

	t.Cleanup(w.stopAll)

	const source = "P001.md"
	const before = "# Plan\n\n- [ ] one\n"
	path := filepath.Join(root, source)
	if err := os.WriteFile(path, []byte(before), 0o644); err != nil {
		t.Fatal(err)
	}
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindDocument, Format: workbench.FormatMarkdown,
		Label: "P001", Source: source, Content: before,
	})
	if err != nil {
		t.Fatal(err)
	}
	// Windows a rescan has no file for: one showing text that came from nowhere,
	// and one running a command.
	loose, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindDocument, Format: workbench.FormatMarkdown, Label: "loose", Content: before,
	})
	if err != nil {
		t.Fatal(err)
	}
	const logged = "run.log"
	if err := os.WriteFile(filepath.Join(root, logged), []byte("starting\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	terminal, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindTerminal, Label: "dev", Source: logged, Command: []string{"/bin/cat"},
	})
	if err != nil {
		t.Fatal(err)
	}

	page, err := w.Content(id)
	if err != nil {
		t.Fatal(err)
	}
	epoch := page.ViewportEpoch
	if epoch == 0 {
		t.Fatal("Content gave the page no viewport epoch")
	}
	if err := w.ReportViewport(id, ViewportReport{Epoch: epoch, Seq: 3, Available: true, Selected: true}); err != nil {
		t.Fatal(err)
	}

	w.documents.rescan()
	mu.Lock()
	untouched := len(pushed)
	mu.Unlock()
	if untouched != 0 {
		t.Fatalf("rescan pushed %d documents for an unchanged file", untouched)
	}

	// The same length, so only the timestamp says the checkbox moved.
	const after = "# Plan\n\n- [x] one\n"
	if err := os.WriteFile(path, []byte(after), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(root, logged), []byte("finished\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	stamp := time.Now().Add(2 * time.Second)
	for _, changed := range []string{path, filepath.Join(root, logged)} {
		if err := os.Chtimes(changed, stamp, stamp); err != nil {
			t.Fatal(err)
		}
	}

	w.documents.rescan()
	mu.Lock()
	sent, ok := pushed[id]
	count := len(pushed)
	mu.Unlock()
	if !ok || count != 1 {
		t.Fatalf("rescan pushed %d documents, want the one whose file changed", count)
	}
	if sent.Text != after {
		t.Fatalf("pushed text = %q, want %q", sent.Text, after)
	}
	if sent.ViewportEpoch != epoch {
		t.Fatalf("pushed epoch = %d, want the epoch the page is already reporting against (%d)", sent.ViewportEpoch, epoch)
	}
	if _, sentLoose := pushed[loose]; sentLoose {
		t.Fatal("a document window with no session file was pushed")
	}
	if _, sentTerminal := pushed[terminal]; sentTerminal {
		t.Fatal("a terminal window was pushed")
	}

	// A document that grows past the ceiling stops being one the pane holds a
	// copy of, so the tab keeps the last text small enough to show.
	if err := os.WriteFile(path, make([]byte, workbench.DocumentLimit+1), 0o644); err != nil {
		t.Fatal(err)
	}
	grown := time.Now().Add(4 * time.Second)
	if err := os.Chtimes(path, grown, grown); err != nil {
		t.Fatal(err)
	}
	w.documents.rescan()
	mu.Lock()
	still := pushed[id].Text
	mu.Unlock()
	if still != after {
		t.Fatalf("rescan pushed %d bytes for a file over the ceiling, want the last text it could show", len(still))
	}

	// A push is not a reload: the page's controller is still running, so a
	// report it had already earned must not be fenced off behind a new epoch.
	window, _ := w.window(id)
	rendered, _ := window.document()
	if rendered.viewportEpoch != epoch || rendered.viewportSeq != 3 {
		t.Fatalf("after rescan epoch/seq = %d/%d, want %d/3", rendered.viewportEpoch, rendered.viewportSeq, epoch)
	}

	// Content is a reload, and there the fence is the point.
	if _, err := w.Content(id); err != nil {
		t.Fatal(err)
	}
	if rendered.viewportEpoch != epoch+1 || rendered.viewportSeq != 0 {
		t.Fatalf("after Content epoch/seq = %d/%d, want %d/0", rendered.viewportEpoch, rendered.viewportSeq, epoch+1)
	}
}

// The poller rewrites an open document's text under the registry lock, so
// everything that serves that text has to read it under the same lock.
func TestRescanCannotRaceTheReadsOfTheTextItRewrites(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	w := newWindows(emitFunc(func(string, any) {}), testRegistry(t, root))
	t.Cleanup(w.stopAll)
	const source = "P001.md"
	path := filepath.Join(root, source)
	if err := os.WriteFile(path, []byte("# one\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindDocument, Format: workbench.FormatMarkdown,
		Label: "P001", Source: source, Content: "# one\n",
	})
	if err != nil {
		t.Fatal(err)
	}

	var wg sync.WaitGroup
	wg.Add(2)
	go func() {
		defer wg.Done()
		for i := range 40 {
			if err := os.WriteFile(path, []byte(strings.Repeat("# plan\n", i+1)), 0o644); err != nil {
				t.Error(err)
				return
			}
			w.documents.rescan()
		}
	}()
	go func() {
		defer wg.Done()
		for range 40 {
			if _, err := w.readWindow(id, true); err != nil {
				t.Error(err)
				return
			}
			if _, err := w.RenderDiagrams(id, 42); err != nil {
				t.Error(err)
				return
			}
		}
	}()
	wg.Wait()
}

func openOverview(t *testing.T, w *Windows, owner *SessionState) string {
	t.Helper()
	(&overviewWindow{windows: w}).open(owner)
	owner.mu.Lock()
	defer owner.mu.Unlock()
	if owner.overviewWindow == "" {
		t.Fatal("the Overview tab did not open")
	}
	return owner.overviewWindow
}

func TestOverviewWindowOpensOncePinnedAndFirst(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	id := openOverview(t, w, owner)
	if again := openOverview(t, w, owner); again != id {
		t.Fatalf("showing the session again opened a second Overview tab %q", again)
	}
	tabs := w.Surfaces(owner.Slug()).Tabs
	if len(tabs) != 1 {
		t.Fatalf("tabs = %+v, want the one Overview tab", tabs)
	}
	if tab := tabs[0]; tab.Kind != string(workbench.KindOverview) || tab.Label != overviewWindowLabel || !tab.Pinned {
		t.Fatalf("Overview tab = %+v", tab)
	}
}

func TestOverviewWindowRefusesClose(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	id := openOverview(t, w, owner)
	if err := w.Close(id); !errors.Is(err, ErrOverviewWindowPinned) {
		t.Fatalf("Close = %v, want ErrOverviewWindowPinned", err)
	}
	if !w.exists(id) {
		t.Fatal("a refused close removed the Overview tab")
	}
}

func TestOverviewWindowGoesWithItsSession(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	id := openOverview(t, w, owner)
	w.stop(owner)
	if w.exists(id) {
		t.Fatal("teardown left the Overview tab open")
	}
}

func TestOverviewWindowStaysLeftmost(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	overview := openOverview(t, w, owner)
	docs := openDocuments(t, w, owner, 2)

	if err := w.Reorder(owner.Slug(), overview, 2); !errors.Is(err, ErrOverviewWindowPinned) {
		t.Fatalf("moving the Overview tab = %v, want ErrOverviewWindowPinned", err)
	}
	if err := w.Reorder(owner.Slug(), docs[1], 0); !errors.Is(err, ErrOverviewWindowPinned) {
		t.Fatalf("moving a tab before the Overview tab = %v, want ErrOverviewWindowPinned", err)
	}
	if err := w.Reorder(owner.Slug(), docs[1], 1); err != nil {
		t.Fatal(err)
	}
	if got, want := tabIDs(w, owner.Slug()), []string{overview, docs[1], docs[0]}; !slices.Equal(got, want) {
		t.Fatalf("order = %v, want %v", got, want)
	}
}

func TestOverviewWindowIsTheWorkbenchsToOpen(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	_, err := w.openWindow(w.shown(), workbench.WindowOptions{Kind: workbench.KindOverview, Label: "Overview"})
	if !errors.Is(err, ErrOverviewWindowReserved) {
		t.Fatalf("an agent opening an Overview tab = %v, want ErrOverviewWindowReserved", err)
	}
}

// A shell is the user's to ask for: the session opens on its Overview tab, + adds
// a shell, and showing the session again does not bring a closed one back.
func TestOverviewWindowOpensInPlaceOfAShell(t *testing.T) {
	r := newFakeClient()
	opts, boot := testOptions(t)
	boot.shell = func(dir string) []string { return []string{"/bin/cat", dir} }
	c := testWorkbench(t, r, opts)
	reg, windows := c.Sessions, c.Windows

	startWorkbench(t, c, opts)
	owner := shownSession(t, reg)

	waitFor(t, "the Overview tab", func() bool { return len(windows.surfaces(owner).Tabs) == 1 })
	if tab := windows.surfaces(owner).Tabs[0]; tab.Kind != string(workbench.KindOverview) {
		t.Fatalf("first tab = %+v, want the Overview tab", tab)
	}

	id, err := windows.OpenShell(owner.Slug())
	if err != nil {
		t.Fatal(err)
	}
	tabs := windows.surfaces(owner).Tabs
	if len(tabs) != 2 || tabs[1].ID != id || tabs[1].Label != shellWindowLabel {
		t.Fatalf("tabs after + = %+v", tabs)
	}
	window, _ := windows.window(id)
	if window.opts.Cwd != opts.SessionRoot || !window.opts.CloseOnExit {
		t.Fatalf("shell options = %+v", window.opts)
	}

	if err := windows.Close(id); err != nil {
		t.Fatal(err)
	}
	reg.reveal(owner)
	if err := reg.Show(owner.Slug()); err != nil {
		t.Fatal(err)
	}
	if tabs := windows.surfaces(owner).Tabs; len(tabs) != 1 {
		t.Fatalf("showing the session again reopened a shell: %+v", tabs)
	}
}

func lastReplay(t *testing.T, r *fakeClient, id string) (string, bool) {
	t.Helper()
	r.mu.Lock()
	chunk, ok := r.events[windowDataName+id].(Output)
	r.mu.Unlock()
	if !ok || !chunk.Replay {
		return "", false
	}
	return string(chunk.Data), true
}

func TestMountingALaunchedTerminalAttachesToItsProcess(t *testing.T) {
	t.Parallel()
	w, renderer := testWindows(t)
	id, err := w.openAgentWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindTerminal, Label: "shell", Cwd: t.TempDir(), Command: []string{"/bin/cat"},
	})
	if err != nil {
		t.Fatal(err)
	}
	window, _ := w.window(id)
	terminal, _ := window.terminal()
	pid := ptyPid(terminal.process)
	if err := w.Write(id, []byte("before mount\n")); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the line to reach retained output", func() bool {
		text, _ := w.readWindow(id, true)
		return strings.Contains(text.Text, "before mount")
	})

	if err := attachTab(w, renderer, id, 120, 36); err != nil {
		t.Fatal(err)
	}
	if ptyPid(terminal.process) != pid {
		t.Fatal("mounting a launched terminal forked another process")
	}
	cols, rows, err := ptySize(terminal.process)
	if err != nil || cols != 120 || rows != 36 {
		t.Fatalf("mounted PTY size = %dx%d, %v, want 120x36", cols, rows, err)
	}
	if replay, ok := lastReplay(t, renderer, id); !ok || !strings.Contains(replay, "before mount") {
		t.Fatalf("mount replay = %q, %v, want the retained line", replay, ok)
	}
	if chunk := lastOutput(renderer, id); !chunk.First {
		t.Fatalf("first mount replay = %#v, want it marked first", chunk)
	}

	if err := attachTab(w, renderer, id, 120, 36); err != nil {
		t.Fatal(err)
	}
	if chunk := lastOutput(renderer, id); !chunk.Replay || chunk.First {
		t.Fatalf("remount replay = %#v, want a replay not marked first", chunk)
	}
}

func lastOutput(r *fakeClient, id string) Output {
	r.mu.Lock()
	defer r.mu.Unlock()
	chunk, _ := r.events[windowDataName+id].(Output)
	return chunk
}

func TestLaunchingAMountedTerminalChangesNothing(t *testing.T) {
	t.Parallel()
	w, renderer := testWindows(t)
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindTerminal, Label: "shell", Cwd: t.TempDir(), Command: []string{"/bin/cat"},
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := attachTab(w, renderer, id, 120, 36); err != nil {
		t.Fatal(err)
	}
	window, _ := w.window(id)
	terminal, _ := window.terminal()
	pid := ptyPid(terminal.process)

	if err := w.terminals.launch(id, unmountedCols, unmountedRows); err != nil {
		t.Fatal(err)
	}
	if ptyPid(terminal.process) != pid {
		t.Fatal("launching a mounted terminal forked another process")
	}
	cols, rows, err := ptySize(terminal.process)
	if err != nil || cols != 120 || rows != 36 {
		t.Fatalf("PTY size after launch = %dx%d, %v, want 120x36", cols, rows, err)
	}
	if replay, ok := lastReplay(t, renderer, id); ok {
		t.Fatalf("launch sent the mounted page a replay: %q", replay)
	}
}

func TestMountingAFailedTerminalReplaysItsOutput(t *testing.T) {
	t.Parallel()
	w, renderer := testWindows(t)
	id, err := w.openAgentWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindTerminal, Label: "failing", Cwd: t.TempDir(), CloseOnExit: true,
		Command: []string{"/bin/sh", "-c", "printf boom; exit 3"},
	})
	if err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the exit to be reported", func() bool {
		renderer.mu.Lock()
		defer renderer.mu.Unlock()
		_, reported := renderer.events[windowExitName+id]
		return reported
	})

	if err := attachTab(w, renderer, id, 80, 24); err != nil {
		t.Fatalf("mounting a failed terminal = %v, want its output replayed", err)
	}
	if replay, ok := lastReplay(t, renderer, id); !ok || !strings.Contains(replay, "boom") {
		t.Fatalf("mount replay = %q, %v, want the failed output", replay, ok)
	}
	if chunk := lastOutput(renderer, id); chunk.First {
		t.Fatalf("a finished process's replay = %#v, want it not marked first", chunk)
	}
}

func TestAFailedLaunchLeavesNoTab(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	_, err := w.openAgentWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindTerminal, Label: "nowhere", Cwd: filepath.Join(t.TempDir(), "missing"),
		Command: []string{"/bin/cat"},
	})
	if err == nil {
		t.Fatal("launching in a missing directory succeeded")
	}
	if ids := w.list(); len(ids) != 0 {
		t.Fatalf("a failed launch left tabs open: %v", ids)
	}
}

func TestRetainedTerminalReadsRunningAndFinalOutputAcrossInputBarrier(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name, status, command string
		code                  int
	}{
		{"success", tabStatusSucceeded, "printf first-marker; IFS= read -r release; printf final-marker; exit 0", 0},
		{"failure", tabStatusFailed, "printf first-marker; IFS= read -r release; printf final-marker; exit 3", 3},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w, renderer := testWindows(t)
			id, err := w.openAgentWindow(w.shown(), workbench.WindowOptions{
				Kind: workbench.KindTerminal, Label: tc.name, Cwd: t.TempDir(),
				Command: []string{"/bin/sh", "-c", tc.command},
			})
			if err != nil {
				t.Fatal(err)
			}
			waitFor(t, "the first marker before releasing the command", func() bool {
				read, err := w.readWindow(id, true)
				return err == nil && strings.Contains(read.Text, "first-marker")
			})
			read, err := w.readWindow(id, true)
			if err != nil || read.Terminal == nil || read.Terminal.Status != tabStatusRunning || read.Terminal.ExitCode != nil || strings.Contains(read.Text, "final-marker") {
				t.Fatalf("running snapshot = %+v, %v", read, err)
			}
			if err := w.Write(id, []byte("\n")); err != nil {
				t.Fatal(err)
			}
			waitFor(t, "the completed snapshot", func() bool {
				read, err := w.readWindow(id, true)
				return err == nil && read.Terminal != nil && read.Terminal.ExitCode != nil
			})
			for range 3 {
				read, err := w.readWindow(id, true)
				if err != nil || read.Terminal == nil || read.Terminal.Status != tc.status || read.Terminal.ExitCode == nil || *read.Terminal.ExitCode != tc.code || !strings.Contains(read.Text, "final-marker") {
					t.Fatalf("retained snapshot = %+v, %v", read, err)
				}
				if err := attachTab(w, renderer, id, 80, 24); err != nil {
					t.Fatal(err)
				}
				chunk := lastOutput(renderer, id)
				if !chunk.Replay || chunk.First || chunk.ExitCode == nil || *chunk.ExitCode != tc.code || !strings.Contains(string(chunk.Data), "final-marker") {
					t.Fatalf("completed replay = %+v, %q", chunk, chunk.Data)
				}
			}
			if err := w.Close(id); err != nil {
				t.Fatal(err)
			}
			if _, err := w.readWindow(id, true); err == nil {
				t.Fatal("explicit close retained a readable result")
			}
		})
	}
}

func TestSilentTerminalTabsDistinguishRunningSuccessFailureAndSignals(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name, command, status string
		code                  int
		stopped               bool
	}{
		{"success", "IFS= read -r release; exit 0", tabStatusSucceeded, 0, false},
		{"failure", "IFS= read -r release; exit 137", tabStatusFailed, 137, false},
		{"signal", "IFS= read -r release; kill -KILL $$", tabStatusFailed, -1, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			w, _ := testWindows(t)
			id, err := w.openAgentWindow(w.shown(), workbench.WindowOptions{
				Kind: workbench.KindTerminal, Label: tc.name, Cwd: t.TempDir(),
				Command: []string{"/bin/sh", "-c", tc.command},
			})
			if err != nil {
				t.Fatal(err)
			}
			read, err := w.readWindow(id, true)
			if err != nil || read.Text != "" || read.Terminal == nil || read.Terminal.Status != tabStatusRunning || read.Terminal.ExitCode != nil {
				t.Fatalf("silent running snapshot = %+v, %v", read, err)
			}
			if tab := w.surfaces(w.shown()).Tabs[0]; tab.Status != tabStatusRunning || tab.ExitCode != nil || tab.Stopped {
				t.Fatalf("running tab = %+v", tab)
			}
			if err := w.Write(id, []byte("\n")); err != nil {
				t.Fatal(err)
			}
			waitFor(t, "silent completion", func() bool {
				read, err = w.readWindow(id, true)
				return err == nil && read.Terminal.ExitCode != nil
			})
			if strings.TrimSpace(read.Text) != "" || read.Terminal.Status != tc.status || *read.Terminal.ExitCode != tc.code {
				t.Fatalf("silent completed snapshot = %+v", read)
			}
			tab := w.surfaces(w.shown()).Tabs[0]
			if tab.Status != tc.status || tab.Stopped != tc.stopped || (tab.ExitCode == nil) != tc.stopped || (tab.ExitCode != nil && int(*tab.ExitCode) != tc.code) {
				t.Fatalf("completed tab = %+v, want %s, code %d, stopped %t", tab, tc.status, tc.code, tc.stopped)
			}
		})
	}
}

func TestTerminalCompletionCommitsBeforeLiveExitAndSerializesReadsAndReplay(t *testing.T) {
	t.Parallel()
	reg := testRegistry(t, t.TempDir())
	entered, release := make(chan struct{}), make(chan struct{})
	var w *Windows
	var terminal *terminalContent
	w = newWindows(emitFunc(func(event string, payload any) {
		if !strings.HasPrefix(event, windowExitName) {
			return
		}
		id := strings.TrimPrefix(event, windowExitName)
		if terminal.stream.mu.TryLock() {
			terminal.stream.mu.Unlock()
			t.Error("live exit escaped terminal stream ordering")
		}
		if err := w.with(id, func(window *agentWindow) error {
			if terminal.exit == nil || terminal.exit.code != payload.(int) {
				t.Error("live exit preceded committed completion metadata")
			}
			return nil
		}); err != nil {
			t.Error(err)
		}
		close(entered)
		<-release
	}),

		reg)

	t.Cleanup(w.stopAll)
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindTerminal, Label: "ordered", Command: []string{"/bin/cat"},
	})
	if err != nil {
		t.Fatal(err)
	}
	window, _ := w.window(id)
	terminal, _ = window.terminal()
	completed := make(chan struct{})
	close(completed)
	terminal.process = &PTY{exited: completed}
	terminal.stream.ring.Write([]byte("final-marker"))
	exited := make(chan struct{})
	go func() { w.terminals.exited(id, processExit{}); close(exited) }()
	<-entered
	readDone := make(chan workbench.WindowRead, 1)
	go func() {
		read, err := w.readWindow(id, true)
		if err != nil {
			t.Error(err)
		}
		readDone <- read
	}()
	attachDone := make(chan error, 1)
	go func() { attachDone <- attachTab(w, nil, id, 80, 24) }()
	close(release)
	<-exited
	read := <-readDone
	if read.Text != "final-marker" || read.Terminal == nil || read.Terminal.Status != tabStatusSucceeded || read.Terminal.ExitCode == nil || *read.Terminal.ExitCode != 0 {
		t.Fatalf("ordered snapshot = %+v", read)
	}
	if err := <-attachDone; err != nil {
		t.Fatal(err)
	}
	*read.Terminal.ExitCode = 9
	read, err = w.readWindow(id, true)
	if err != nil || *read.Terminal.ExitCode != 0 {
		t.Fatalf("snapshot mutated retained exit code: %+v, %v", read, err)
	}
}

func TestTerminalReadAttachAndCloseCanRaceWithoutInventingCompletion(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	for range 30 {
		id, err := w.openAgentWindow(w.shown(), workbench.WindowOptions{
			Kind: workbench.KindTerminal, Label: "race", Cwd: t.TempDir(), Command: []string{"/bin/cat"},
		})
		if err != nil {
			t.Fatal(err)
		}
		start := make(chan struct{})
		done := make(chan struct{}, 3)
		go func() {
			<-start
			read, err := w.readWindow(id, true)
			if err == nil && (read.Terminal == nil || read.Terminal.Status != tabStatusRunning || read.Terminal.ExitCode != nil) {
				t.Errorf("close invented completion: %+v", read)
			}
			done <- struct{}{}
		}()
		go func() { <-start; _ = attachTab(w, nil, id, 80, 24); done <- struct{}{} }()
		go func() { <-start; _ = w.Close(id); done <- struct{}{} }()
		close(start)
		for range 3 {
			select {
			case <-done:
			case <-time.After(5 * time.Second):
				t.Fatal("read, attach and close deadlocked")
			}
		}
	}
}

func TestConcurrentLaunchAndMountStartOnlyOneTerminalProcess(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	dir := t.TempDir()
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindTerminal, Label: "once", Cwd: dir,
		Command: []string{"/bin/sh", "-c", "printf launched >> launches; IFS= read -r release"},
	})
	if err != nil {
		t.Fatal(err)
	}
	start := make(chan struct{})
	done := make(chan error, 8)
	for range 4 {
		go func() { <-start; done <- attachTab(w, nil, id, 80, 24) }()
		go func() { <-start; done <- w.terminals.launch(id, 80, 24) }()
	}
	close(start)
	for range 8 {
		if err := <-done; err != nil {
			t.Fatal(err)
		}
	}
	if err := w.Write(id, []byte("\n")); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the single launched process to finish", func() bool {
		read, err := w.readWindow(id, true)
		return err == nil && read.Terminal.ExitCode != nil
	})
	launches, err := os.ReadFile(filepath.Join(dir, "launches"))
	if err != nil || string(launches) != "launched" {
		t.Fatalf("process launches = %q, %v", launches, err)
	}
}

// Catches a tab already open on the document left where it was, or a second
// click on the same item that no longer scrolls.
func TestOpeningADocumentAtALineMovesTheOpenTabThere(t *testing.T) {
	t.Parallel()
	w, r := testWindows(t)
	const doc = "thoughts/shared/todos/T1-rollout.md"
	id, err := w.openStructural(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindDocument, Label: "Rollout", Source: doc, Content: "- [ ] Merge\n",
	})
	if err != nil {
		t.Fatal(err)
	}
	w.newDocument = func(*SessionState, string, int) (workbench.WindowOptions, error) {
		t.Fatal("a second tab opened on a document already up")
		return workbench.WindowOptions{}, nil
	}
	pushed := func() Document {
		t.Helper()
		r.mu.Lock()
		defer r.mu.Unlock()
		got, ok := r.events[windowContentName+id].(Document)
		if !ok {
			t.Fatalf("no document pushed at %s: %v", id, r.events)
		}
		return got
	}

	for want := uint64(1); want <= 2; want++ {
		got, err := w.OpenDocumentAt(w.shown().Slug(), doc, 7)
		if err != nil || got != id {
			t.Fatalf("OpenDocumentAt = %q, %v; want the open tab %q", got, err, id)
		}
		if sent := pushed(); sent.Line != 7 || sent.Focus != want {
			t.Fatalf("pushed line %d focus %d, want line 7 focus %d", sent.Line, sent.Focus, want)
		}
	}
	if selected := w.Surfaces(w.shown().Slug()).Selected; selected != id {
		t.Fatalf("selected %q, want the document %q", selected, id)
	}
}

// Catches a second line of a file landing in the editor tab that is still at the first, or a
// repeated press opening another copy.
func TestEachLineOfAFileGetsOneEditorTab(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	w.newDocument = func(_ *SessionState, name string, line int) (workbench.WindowOptions, error) {
		return workbench.WindowOptions{
			Kind: workbench.KindTerminal, Label: "Editor", Command: []string{"/bin/cat"},
			Source: fmt.Sprintf("src/api/%s:%d", name, line),
		}, nil
	}
	if _, err := w.openWindow(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindTerminal, Label: "Editor", Source: "send.go", Command: []string{"/bin/cat"},
	}); err != nil {
		t.Fatal(err)
	}
	open := func(line int) string {
		t.Helper()
		id, err := w.OpenDocumentAt(w.shown().Slug(), "send.go", line)
		if err != nil {
			t.Fatal(err)
		}
		return id
	}
	first, second := open(41), open(327)
	// Nothing drives a tab that takes no keyboard, so an editor must run by itself.
	if err := w.Write(first, []byte("x")); err != nil {
		t.Fatalf("the editor did not start: %v", err)
	}
	if first == second || open(41) != first || len(w.list()) != 3 {
		t.Fatalf("line 41 opened %q, line 327 %q, windows %v", first, second, w.list())
	}
	if selected := w.Surfaces(w.shown().Slug()).Selected; selected != first {
		t.Fatalf("selected %q, want %q", selected, first)
	}
}

// Catches a new tab announced before its line is set, so the page's first read
// of it has no item to mark.
func TestADocumentOpenedAtALineCarriesItInItsFirstContent(t *testing.T) {
	t.Parallel()
	const doc = "thoughts/shared/todos/T1-rollout.md"
	var mu sync.Mutex
	var w *Windows
	first := map[string]Document{}
	w = newWindows(emitFunc(func(event string, payload any) {
		mu.Lock()
		defer mu.Unlock()
		surfaces, ok := payload.(Surfaces)
		if event != windowsName || !ok || w == nil {
			return
		}
		for _, tab := range surfaces.Tabs {
			if _, seen := first[tab.ID]; seen || tab.Kind != string(workbench.KindDocument) {
				continue
			}
			if got, err := w.Content(tab.ID); err == nil {
				first[tab.ID] = got
			}
		}
	}), testRegistry(t, t.TempDir()))
	t.Cleanup(w.stopAll)
	w.newDocument = func(*SessionState, string, int) (workbench.WindowOptions, error) {
		return workbench.WindowOptions{Kind: workbench.KindDocument, Label: "Rollout", Source: doc, Content: "- [ ] Merge\n"}, nil
	}

	id, err := w.OpenDocumentAt(w.shown().Slug(), doc, 7)
	if err != nil {
		t.Fatal(err)
	}
	mu.Lock()
	defer mu.Unlock()
	got, ok := first[id]
	if !ok {
		t.Fatalf("the new tab %q was never announced", id)
	}
	if got.Line != 7 {
		t.Fatalf("the first content read line %d, want 7", got.Line)
	}
}

// Catches an open tab selected before it is aimed, so a page mounting on the
// selection can read it unaimed.
func TestADocumentAlreadyOpenIsAimedBeforeItIsSelected(t *testing.T) {
	t.Parallel()
	const doc = "thoughts/shared/todos/T1-rollout.md"
	var mu sync.Mutex
	var order []string
	w := newWindows(emitFunc(func(event string, payload any) {
		mu.Lock()
		defer mu.Unlock()
		switch got := payload.(type) {
		case Document:
			if got.Line == 7 {
				order = append(order, "aimed")
			}
		case Surfaces:
			if got.Selected != "" {
				order = append(order, "selected "+got.Selected)
			}
		}
	}), testRegistry(t, t.TempDir()))
	t.Cleanup(w.stopAll)
	id, err := w.openStructural(w.shown(), workbench.WindowOptions{
		Kind: workbench.KindDocument, Label: "Rollout", Source: doc, Content: "- [ ] Merge\n",
	})
	if err != nil {
		t.Fatal(err)
	}
	mu.Lock()
	order = nil
	mu.Unlock()

	if _, err := w.OpenDocumentAt(w.shown().Slug(), doc, 7); err != nil {
		t.Fatal(err)
	}
	mu.Lock()
	defer mu.Unlock()
	if want := []string{"aimed", "selected " + id}; !reflect.DeepEqual(order, want) {
		t.Fatalf("events %q, want %q", order, want)
	}
}

// Catches a todo opened from the dashboard landing in whichever session happens
// to be on screen.
func TestOpeningADocumentAtALineOpensItInTheNamedSession(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	reg := testRegistry(t, sessionDir(t, root, "onscreen"))
	other := reg.add(sessionDir(t, root, "elsewhere"), []string{"/bin/cat"}, os.Environ())
	w := newWindows(emitFunc(newFakeClient().Emit), reg)
	t.Cleanup(w.stopAll)
	var openedIn *SessionState
	w.newDocument = func(owner *SessionState, name string, _ int) (workbench.WindowOptions, error) {
		openedIn = owner
		return workbench.WindowOptions{Kind: workbench.KindDocument, Label: "Rollout", Source: name}, nil
	}

	if _, err := w.OpenDocumentAt("elsewhere", "thoughts/shared/todos/T1-rollout.md", 3); err != nil {
		t.Fatal(err)
	}
	if openedIn != other {
		t.Fatalf("the document opened in %v, want the named session", openedIn)
	}
	if _, err := w.OpenDocumentAt("nowhere", "thoughts/shared/todos/T1-rollout.md", 3); err == nil {
		t.Fatal("a session that is not loaded opened a document")
	}
}

// Catches a terminal left out of the set a client re-attaches after a stream
// break, or one listed with a size before it has started.
func TestTerminalsListsEachSessionsConversationAndTerminalTabs(t *testing.T) {
	t.Parallel()
	reg, term, windows := testKernel(t, newFakeClient().Emit)
	root := t.TempDir()
	alpha := reg.add(sessionDir(t, root, "alpha"), []string{"/bin/cat"}, os.Environ())
	beta := reg.add(sessionDir(t, root, "beta"), []string{"/bin/cat"}, os.Environ())
	if err := term.Drive(alpha.terminal, Size{Cols: 80, Rows: 24}); err != nil {
		t.Fatal(err)
	}
	command := workbench.WindowOptions{Kind: workbench.KindTerminal, Label: "tab", Cwd: t.TempDir(), Command: []string{"/bin/cat"}}
	tab, err := windows.openAgentWindow(alpha, command)
	if err != nil {
		t.Fatal(err)
	}
	if err := windows.Resize(tab, 100, 30); err != nil {
		t.Fatal(err)
	}
	shell, err := windows.openShell(beta, command)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := windows.openWindow(beta, workbench.WindowOptions{Kind: workbench.KindDocument, Label: "notes", Content: "x"}); err != nil {
		t.Fatal(err)
	}

	listed := func(slug string) map[string]SessionTerminal {
		out := map[string]SessionTerminal{}
		for _, terminal := range windows.Terminals(slug) {
			out[terminal.ID] = terminal
		}
		return out
	}
	want := map[string]SessionTerminal{
		alpha.terminal: {ID: alpha.terminal, Kind: TerminalConversation, Size: &Size{Cols: 80, Rows: 24}},
		tab:            {ID: tab, Kind: TerminalTab, Size: &Size{Cols: 100, Rows: 30}},
		beta.terminal:  {ID: beta.terminal, Kind: TerminalConversation},
		shell:          {ID: shell, Kind: TerminalTab},
	}
	if got := listed(""); !reflect.DeepEqual(got, want) {
		t.Fatalf("every session's terminals = %+v, want %+v", got, want)
	}
	if got := listed("beta"); !reflect.DeepEqual(got, map[string]SessionTerminal{beta.terminal: want[beta.terminal], shell: want[shell]}) {
		t.Fatalf("beta's terminals = %+v", got)
	}
}

func TestExitPreservesShellIdentityAndWaitingCommandStatus(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	shell, err := w.openShell(owner, workbench.WindowOptions{
		Kind: workbench.KindTerminal, Icon: workbench.IconShell, Command: []string{"sh"},
	})
	if err != nil {
		t.Fatal(err)
	}
	command, err := w.openWindow(owner, workbench.WindowOptions{
		Kind: workbench.KindTerminal, Icon: workbench.IconCommand, Command: []string{"go", "test"},
		Label: "command", CommandName: "go test", Attention: true,
	})
	if err != nil {
		t.Fatal(err)
	}
	w.terminals.exited(shell, processExit{code: 2})
	w.terminals.exited(command, processExit{code: 3})
	tabs := w.surfaces(owner).Tabs
	if tabs[0].Icon != workbench.IconShell || tabs[0].Status != tabStatusFailed || tabs[0].ExitCode == nil || *tabs[0].ExitCode != 2 {
		t.Fatalf("shell = %+v", tabs[0])
	}
	if tabs[1].Status != tabStatusWaiting || tabs[1].ExitCode == nil || *tabs[1].ExitCode != 3 || tabs[1].CommandName != "go test" || tabs[1].Label != "command" {
		t.Fatalf("waiting command = %+v", tabs[1])
	}
}
