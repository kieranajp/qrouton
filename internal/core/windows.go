package core

import (
	"context"
	"os"
	"path"
	"path/filepath"

	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// Windows is the service the agent's window tools and the session's page both
// reach a tab through: the registry of open tabs, plus the document poll, the
// terminal processes and the diagram worker, each owning what only it touches.
type Windows struct {
	*registry
	documents   *documents
	terminals   *terminals
	diagrams    *diagramWorker
	newShell    func(owner *SessionState) (string, error)
	newDocument func(owner *SessionState, name string, line int) (workbench.WindowOptions, error)
	stopFollow  context.CancelFunc
}

func newWindows(events Events, sessions *Sessions) *Windows {
	tabs := newRegistry(events, sessions)
	ctx, stop := context.WithCancel(context.Background())
	w := &Windows{
		registry:   tabs,
		documents:  newDocuments(events, tabs),
		terminals:  newTerminals(events, tabs),
		diagrams:   newDiagramWorker(events),
		stopFollow: stop,
	}
	go w.documents.follow(ctx)
	go w.terminals.watchForeground(ctx)
	return w
}

// OpenShell opens another terminal in the session's right pane and returns its
// id, so the page can select the tab the user just asked for.
func (w *Windows) OpenShell(slug string) (string, error) {
	owner := w.sessions.BySlug(slug)
	if owner == nil {
		return "", UnknownSession(slug)
	}
	if w.newShell == nil {
		return "", ErrNoShellCommand
	}
	return w.newShell(owner)
}

// OpenDocument returns the window already showing the named document, or opens
// one. The name is session-relative.
func (w *Windows) OpenDocument(slug, name string) (string, error) {
	return w.OpenDocumentAt(slug, name, 0)
}

// OpenDocumentAt opens a session's document at a one-based line. Zero keeps
// the position of a document already open.
func (w *Windows) OpenDocumentAt(slug, name string, line int) (string, error) {
	return w.showDocument(slug, name, line, nil)
}

// OpenDocumentInView shares the tab, leaving the choice and scroll position
// to the caller. A terminal editor has no rendered document to scroll.
func (w *Windows) OpenDocumentInView(slug, name string, line int, show func(string, *Document) error) (string, error) {
	return w.showDocument(slug, name, line, show)
}

func (w *Windows) showDocument(slug, name string, line int, show func(string, *Document) error) (string, error) {
	if name == "" {
		return "", ErrNoDocumentName
	}
	owner := w.sessions.BySlug(slug)
	if owner == nil {
		return "", UnknownSession(slug)
	}
	w.sourceMu.Lock()
	defer w.sourceMu.Unlock()
	id, exists := w.showing(owner, name)
	if exists && line > 0 && !w.rendered(id) {
		// An editor cannot be moved to a line, so the line gets a tab of its own.
		exists = false
	}
	if !exists {
		if w.newDocument == nil {
			return "", ErrNoEditorCommand
		}
		opts, err := w.newDocument(owner, name, line)
		if err != nil {
			return "", err
		}
		// The name may be short for the file that an open tab already shows.
		if id, exists = w.showing(owner, opts.Source); !exists {
			opts.Span = workbench.LineSpan{}
			if show == nil {
				opts.Span.Line = line
			}
			if id, err = w.openStructural(owner, opts); err != nil {
				return "", err
			}
			// A window that opens the tab leaves the keyboard elsewhere, so nothing else starts it.
			if err = w.launchTerminal(id, opts); err != nil {
				return "", err
			}
		}
	}
	if show != nil {
		w.documents.publish.Lock()
		defer w.documents.publish.Unlock()
		var doc *Document
		if line > 0 {
			if err := w.with(id, func(window *agentWindow) error {
				if _, ok := window.document(); ok {
					value := documentFor(window)
					doc = &value
				}
				return nil
			}); err != nil {
				return "", err
			}
		}
		return id, show(id, doc)
	}
	if exists && line != 0 {
		if err := w.focusLine(id, line); err != nil {
			return "", err
		}
	}
	return id, w.selectWindow(owner, id)
}

func (w *Windows) rendered(id string) bool {
	var rendered bool
	_ = w.with(id, func(window *agentWindow) error {
		_, rendered = window.document()
		return nil
	})
	return rendered
}

// focusLine points a rendered document at a line and pushes it, so its page
// scrolls there. An editor tab has no line to move to.
func (w *Windows) focusLine(id string, line int) error {
	w.documents.publish.Lock()
	defer w.documents.publish.Unlock()
	var doc Document
	var rendered bool
	err := w.with(id, func(window *agentWindow) error {
		content, ok := window.document()
		if !ok {
			return nil
		}
		window.opts.Span = workbench.LineSpan{Line: line}
		content.focus++
		doc, rendered = documentFor(window), true
		return nil
	})
	if err != nil || !rendered {
		return err
	}
	w.events.WindowContent(id, doc)
	return nil
}

func (w *Windows) Select(slug, id string) error { return w.selectBySlug(slug, id) }

// Reorder moves one of a session's tabs to a position in its whole strip. The
// index counts every tab the session has open, not the ones the strip found
// room to draw.
func (w *Windows) Reorder(slug, id string, to int) error { return w.reorder(slug, id, to) }

// openAgentWindow opens a tab for the agent and runs a terminal's command at
// once, so it does not wait for the session to be on screen.
func (w *Windows) openAgentWindow(owner *SessionState, opts workbench.WindowOptions) (string, error) {
	id, err := w.openWindow(owner, opts)
	if err == nil {
		err = w.launchTerminal(id, opts)
	}
	if err != nil {
		return "", err
	}
	return id, nil
}

// launchTerminal runs a new terminal tab's command, and drops the tab if it cannot start.
func (w *Windows) launchTerminal(id string, opts workbench.WindowOptions) error {
	if opts.Kind != workbench.KindTerminal {
		return nil
	}
	err := w.terminals.launch(id, unmountedCols, unmountedRows)
	// A later open of the same source may already have replaced this tab.
	if err == nil || !w.exists(id) {
		return nil
	}
	w.discard(id)
	return err
}

func (w *Windows) Attach(id string, from *uint64, deliver Deliver) error {
	return w.terminals.attach(id, from, deliver)
}

// CatchUp sends a client that fell behind a tab's output what the tab still holds.
func (w *Windows) CatchUp(id string, fill Fill) error { return w.terminals.catchUp(id, fill) }

func (w *Windows) Drive(id string, size Size) error {
	return w.terminals.drive(id, size)
}

// ServeDriver replays a tab to its new driver, unless another drove it before.
func (w *Windows) ServeDriver(id string, deliver Deliver) error {
	return w.terminals.serve(id, deliver)
}

// SessionTerminal is one terminal a session holds. Size is nil while it has no process.
type SessionTerminal struct {
	ID   string
	Kind TerminalKind
	Size *Size
}

// Terminals lists the conversation and terminal tabs of the session named
// slug, or of every session when slug is empty.
func (w *Windows) Terminals(slug string) []SessionTerminal {
	var out []SessionTerminal
	for _, state := range w.sessions.all() {
		if slug == "" || state.Slug() == slug {
			out = append(out, SessionTerminal{ID: state.terminal, Kind: TerminalConversation, Size: state.size()})
		}
	}
	w.each(func(id string, window *agentWindow) {
		terminal, ok := window.terminal()
		if !ok || (slug != "" && window.session.Slug() != slug) {
			return
		}
		listed := SessionTerminal{ID: id, Kind: TerminalTab}
		if terminal.process != nil {
			listed.Size = terminal.process.Size()
		}
		out = append(out, listed)
	})
	return out
}

func (w *Windows) Write(id string, data []byte) error { return w.terminals.write(id, data) }

func (w *Windows) Resize(id string, cols, rows int) error { return w.terminals.resize(id, cols, rows) }

// Content is a document window's text, fetched by its page on load.
func (w *Windows) Content(id string) (Document, error) { return w.documents.content(id) }

// RenderDiagrams names every d2 fence in a document window, carrying the SVG of
// the ones already rendered; the rest arrive as WindowDiagram events as they land.
// A window with nothing to draw answers with an empty list rather than an error:
// every Markdown pane calls this, diagrams or not.
func (w *Windows) RenderDiagrams(id string, request uint64) ([]RenderedDiagram, error) {
	text, markdown, err := w.documents.markdown(id)
	if err != nil {
		return nil, err
	}
	if !markdown {
		return []RenderedDiagram{}, nil
	}
	return w.diagrams.render(id, text, request), nil
}

func (w *Windows) ReportViewport(id string, report ViewportReport) error {
	return w.documents.report(id, report)
}

// Close serves the agent's window tool and the tab strip's close control. Wails
// binds exported methods only, so unexporting this silently breaks the tab.
func (w *Windows) Close(id string) error {
	window, ok := w.window(id)
	if !ok {
		return noSuchWindow(id)
	}
	if pinned(window) {
		return ErrOverviewWindowPinned
	}
	w.discard(id)
	return nil
}

// Surfaces answers a session's page on load: the event only fires on a change,
// and the Overview tab opens before anything is subscribed.
func (w *Windows) Surfaces(slug string) Surfaces { return w.surfacesBySlug(slug) }

func (w *Windows) viewport(owner *SessionState, id string) (*workbench.DocumentViewport, error) {
	return w.documents.viewport(owner, id)
}

func (w *Windows) stopAll() {
	w.registry.stopAll()
	w.stopFollow()
	w.diagrams.stop()
}

func (w *Windows) FocusAsset(slug, id string, index int) (workbench.AssetSelection, error) {
	return w.focusAssetBySlug(slug, id, index, true)
}

// FocusAssetInView leaves the choice of tab to the view that asked.
func (w *Windows) FocusAssetInView(slug, id string, index int) (workbench.AssetSelection, error) {
	return w.focusAssetBySlug(slug, id, index, false)
}

func (w *Windows) focusAssetBySlug(slug, id string, index int, selects bool) (workbench.AssetSelection, error) {
	owner := w.sessions.BySlug(slug)
	if owner == nil {
		return workbench.AssetSelection{}, UnknownSession(slug)
	}
	return w.focusAsset(owner, id, index, selects)
}

// OpenDeckAsset opens a file beside the deck the token's window shows. The path
// must resolve inside that window's session, and a directory is refused.
func (w *Windows) OpenDeckAsset(token, rel string) (*os.File, error) {
	root, dir, ok := w.deckDirectory(token)
	if !ok {
		return nil, ErrNoSuchAsset
	}
	return openSessionFile(root, filepath.FromSlash(path.Join(dir, rel)), false)
}

// OpenGalleryAsset opens one asset of the gallery the token's window shows,
// which must be a regular media file inside that window's session, and names
// its media type.
func (w *Windows) OpenGalleryAsset(token string, index int) (*os.File, string, error) {
	ref, ok := w.lookupGalleryAsset(token, index)
	if !ok {
		return nil, "", ErrNoSuchAsset
	}
	file, err := openSessionFile(ref.root, ref.source, true)
	if err != nil {
		return nil, "", err
	}
	media, known := workbench.AssetMedia(file.Name())
	if !known {
		_ = file.Close()
		return nil, "", ErrNoSuchAsset
	}
	return file, media.Type, nil
}

func openSessionFile(root, source string, regularOnly bool) (*os.File, error) {
	name, err := launch.ResolveSessionFile(root, source)
	if err != nil {
		return nil, err
	}
	file, err := os.Open(name)
	if err != nil {
		return nil, err
	}
	info, err := file.Stat()
	if err != nil || info.IsDir() || (regularOnly && !info.Mode().IsRegular()) {
		_ = file.Close()
		return nil, ErrNoSuchAsset
	}
	return file, nil
}
