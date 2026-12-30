package core

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"sync"
	"time"

	"github.com/kieranajp/qrouton/internal/kinds"
	"github.com/kieranajp/qrouton/internal/markdown"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// Document is a document window's text, how its page should render it, the
// session file it came from, if it came from one, and the source lines the page
// should scroll to and mark. Zero lines leave the page at the top.
type Document struct {
	Text          string          `json:"text"`
	Hash          string          `json:"hash"`
	Format        string          `json:"format"`
	Source        string          `json:"source"`
	Path          string          `json:"path,omitempty"`
	Kind          string          `json:"kind,omitempty"`
	Deck          bool            `json:"deck,omitempty"`
	Tells         []string        `json:"tells,omitempty"`
	BySection     bool            `json:"bySection,omitempty"`
	Fields        []string        `json:"fields,omitempty"`
	Problems      []string        `json:"problems,omitempty"`
	AssetToken    string          `json:"assetToken,omitempty"`
	Line          int             `json:"line"`
	To            int             `json:"to"`
	ViewportEpoch uint64          `json:"viewportEpoch,omitempty"`
	Assets        []documentAsset `json:"assets,omitempty"`
	CurrentIndex  int             `json:"currentIndex,omitempty"`
	Revision      uint64          `json:"revision,omitempty"`
	Focus         uint64          `json:"focus,omitempty"`
}

type documentAsset struct {
	Source string `json:"source"`
	Path   string `json:"path,omitempty"`
	URL    string `json:"url"`
	Kind   string `json:"kind"`
}

type ViewportReport struct {
	Epoch     uint64                   `json:"epoch"`
	Seq       uint64                   `json:"seq"`
	Available bool                     `json:"available"`
	Selected  bool                     `json:"selected"`
	Intervals []workbench.LineInterval `json:"intervals"`
}

type documents struct {
	// Keep changes and their pushes in the same order without holding the registry during delivery.
	publish  sync.Mutex
	events   Events
	registry *registry
}

func newDocuments(events Events, reg *registry) *documents {
	return &documents{events: events, registry: reg}
}

func (window *agentWindow) sourcePath() string {
	if window.opts.Source == "" || window.session == nil {
		return ""
	}
	return filepath.Join(window.session.Root(), filepath.FromSlash(window.opts.Source))
}

// contentFor is the half of a tab its kind decides. An unknown kind gets none,
// so it draws as a tab and answers no terminal or document call.
func contentFor(opts workbench.WindowOptions) windowContent {
	switch opts.Kind {
	case workbench.KindTerminal:
		return &terminalContent{stream: newOutputStream(WindowScrollback)}
	case workbench.KindDocument:
		content := &documentContent{}
		if opts.Format == workbench.FormatAssets {
			content.assets = append([]workbench.AssetRef(nil), opts.Assets...)
			content.currentAsset, content.assetRevision = 1, 1
		}
		if opts.Format == workbench.FormatMarkdown {
			content.viewport = workbench.UnmeasuredViewport(opts.Source)
		}
		return content
	}
	return nil
}

func beginDocument(window *agentWindow) {
	rendered, ok := window.document()
	if !ok {
		return
	}
	// The content arrived from a read taken before this stat. A size that no
	// longer matches it means the file moved in between, so it is left unseen
	// for the first rescan to pick up rather than recorded as already read.
	if info, err := os.Stat(window.sourcePath()); err == nil && info.Size() == int64(len(window.opts.Content)) {
		rendered.read.at, rendered.read.size = info.ModTime(), info.Size()
	}
}

// documentFor is a window as its page receives it. It builds and never mutates,
// so the epoch it carries is whatever the caller has already decided on.
func documentFor(window *agentWindow) Document {
	first, last, _ := window.opts.Span.Bounds()
	var kind string
	path := window.sourcePath()
	if path != "" {
		kind = status.DocumentKind(window.opts.Source)
	}
	var viewportEpoch uint64
	if rendered, ok := window.document(); ok && rendered.viewport != nil {
		viewportEpoch = rendered.viewportEpoch
	}
	// Only a deck addresses the asset route, so only a deck is told its token.
	var asset string
	if window.opts.Deck {
		asset = window.asset
	}
	doc := Document{
		Text:          window.opts.Content,
		Hash:          contentHash(window.opts.Content),
		Format:        string(window.opts.Format),
		Source:        window.opts.Source,
		Path:          path,
		Kind:          kind,
		Deck:          window.opts.Deck,
		AssetToken:    asset,
		Line:          first,
		To:            last,
		ViewportEpoch: viewportEpoch,
	}
	if rendered, ok := window.document(); ok {
		doc.Focus = rendered.focus
	}
	if kind == kinds.Audit.Label() {
		audit := status.ReadAudit(window.opts.Content)
		doc.Tells, doc.BySection = audit.Headings, audit.BySection
		doc.Fields, doc.Problems = audit.Fields, audit.Problems
	}
	if rendered, ok := window.document(); ok && window.opts.Format == workbench.FormatAssets {
		var root string
		if window.session != nil {
			root = window.session.Root()
		}
		doc.Assets = make([]documentAsset, len(rendered.assets))
		for i, ref := range rendered.assets {
			// A gallery with no session behind it can still be drawn; only the
			// items that name a file on disk go missing from its menu.
			var path string
			if root != "" {
				path = filepath.Join(root, filepath.FromSlash(ref.Source))
			}
			media, _ := workbench.AssetMedia(ref.Source)
			doc.Assets[i] = documentAsset{Source: ref.Source, Path: path, URL: fmt.Sprintf(galleryAssetURLFormat, window.asset, i+1), Kind: string(media.Kind)}
		}
		doc.CurrentIndex, doc.Revision = rendered.currentAsset, rendered.assetRevision
	}
	return doc
}

func contentHash(text string) string {
	sum := sha256.Sum256([]byte(text))
	return hex.EncodeToString(sum[:])
}

// follow keeps open documents current. A stat a second buys what a file
// watcher would, and reads a write-then-rename the same as a write in place.
func (d *documents) follow(ctx context.Context) {
	ticker := time.NewTicker(documentPoll)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			d.rescan()
		}
	}
}

// rescan pushes every open document whose file has changed to its page. A push
// is not a reload: the same controller keeps reporting against a monotonic
// sequence, so the epoch is reused and the sequence left where it is. Bumping
// either would fence off reports the page is still entitled to send.
func (d *documents) rescan() {
	d.publish.Lock()
	defer d.publish.Unlock()
	type push struct {
		id  string
		doc Document
	}
	var pushes []push
	d.registry.each(func(id string, window *agentWindow) {
		rendered, ok := window.document()
		if !ok {
			return
		}
		path := window.sourcePath()
		if path == "" {
			return
		}
		info, err := os.Stat(path)
		// An unreadable file leaves the tab showing what it last held. A file
		// caught between truncation and rewrite still reads empty for a tick.
		if err != nil || info.IsDir() || info.Size() > workbench.DocumentLimit {
			return
		}
		if info.Size() == rendered.read.size && info.ModTime().Equal(rendered.read.at) {
			return
		}
		text, err := os.ReadFile(path)
		if err != nil {
			return
		}
		rendered.read.at, rendered.read.size = info.ModTime(), info.Size()
		window.opts.Content = string(text)
		// A document becomes a deck, or stops being one, by an edit to its
		// frontmatter, so the flag is read again with the text it describes.
		window.opts.Deck = markdown.Marp(window.opts.Content)
		pushes = append(pushes, push{id: id, doc: documentFor(window)})
	})
	for _, sent := range pushes {
		d.events.WindowContent(sent.id, sent.doc)
	}
}

// content is a document window's text, fetched by its page on load. A load
// restarts the page's sequence counter, so the epoch moves and the viewport
// starts again from nothing measured.
func (d *documents) content(id string) (Document, error) {
	var doc Document
	err := d.registry.with(id, func(window *agentWindow) error {
		if rendered, ok := window.document(); ok && rendered.viewport != nil {
			rendered.viewportEpoch++
			rendered.viewportSeq = 0
			rendered.viewport = workbench.UnmeasuredViewport(window.opts.Source)
		}
		doc = documentFor(window)
		return nil
	})
	if err != nil {
		return Document{}, err
	}
	return doc, nil
}

func (d *documents) markdown(id string) (string, bool, error) {
	var text string
	var rendered bool
	err := d.registry.with(id, func(window *agentWindow) error {
		_, isDocument := window.document()
		rendered = isDocument && window.opts.Format == workbench.FormatMarkdown
		text = window.opts.Content
		return nil
	})
	if err != nil {
		return "", false, err
	}
	return text, rendered, nil
}

func (d *documents) report(id string, report ViewportReport) error {
	return d.registry.with(id, func(window *agentWindow) error {
		rendered, ok := window.document()
		if !ok || rendered.viewport == nil {
			return ErrNoViewport
		}
		if report.Epoch != rendered.viewportEpoch {
			return nil
		}
		if report.Seq <= rendered.viewportSeq {
			return nil
		}
		intervals, err := normalizedIntervals(report.Intervals)
		if err != nil {
			return err
		}
		available := report.Available && report.Selected
		if !available {
			intervals = workbench.NoIntervals()
		}
		rendered.viewportSeq = report.Seq
		rendered.viewport = &workbench.DocumentViewport{
			Source:    window.opts.Source,
			Available: available,
			Selected:  report.Selected,
			Intervals: intervals,
		}
		return nil
	})
}

func (d *documents) viewport(owner *SessionState, id string) (*workbench.DocumentViewport, error) {
	var view *workbench.DocumentViewport
	err := d.registry.with(id, func(window *agentWindow) error {
		if window.session != owner {
			return noSuchWindow(id)
		}
		rendered, ok := window.document()
		if !ok || rendered.viewport == nil {
			return nil
		}
		measured := *rendered.viewport
		measured.Intervals = append(workbench.NoIntervals(), rendered.viewport.Intervals...)
		view = &measured
		return nil
	})
	if err != nil {
		return nil, err
	}
	return view, nil
}

func normalizedIntervals(intervals []workbench.LineInterval) ([]workbench.LineInterval, error) {
	if len(intervals) == 0 {
		return workbench.NoIntervals(), nil
	}
	out := append([]workbench.LineInterval(nil), intervals...)
	for _, interval := range out {
		if interval.Line < 1 || interval.To < interval.Line {
			return nil, fmt.Errorf("%w: %d-%d", ErrInvalidViewport, interval.Line, interval.To)
		}
	}
	sort.Slice(out, func(i, j int) bool {
		if out[i].Line == out[j].Line {
			return out[i].To < out[j].To
		}
		return out[i].Line < out[j].Line
	})
	merged := out[:1]
	for _, interval := range out[1:] {
		last := &merged[len(merged)-1]
		if interval.Line <= last.To+1 {
			if interval.To > last.To {
				last.To = interval.To
			}
			continue
		}
		merged = append(merged, interval)
	}
	return merged, nil
}
