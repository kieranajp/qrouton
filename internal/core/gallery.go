package core

import (
	"fmt"
	"slices"
	"strings"

	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
)

type galleryAssetRef struct{ root, source string }

func admittedWindowOptions(owner *SessionState, opts workbench.WindowOptions) (workbench.WindowOptions, error) {
	if opts.Format != workbench.FormatAssets {
		if len(opts.Assets) != 0 {
			return opts, ErrInvalidAssetGallery
		}
		return opts, nil
	}
	if owner == nil || opts.Kind != workbench.KindDocument || opts.Source != "" || opts.Deck || len(opts.Command) != 0 {
		return opts, ErrInvalidAssetGallery
	}
	names := make([]string, len(opts.Assets))
	for i := range opts.Assets {
		names[i] = opts.Assets[i].Source
	}
	refs, err := launch.AssetReferences(owner.Root(), names)
	if err != nil {
		return opts, fmt.Errorf("%w: %w", ErrInvalidAssetGallery, err)
	}
	opts.Assets = refs
	return opts, nil
}

// OpenGallery selects the tab showing a folder's current media, or opens one.
// The folder is session-relative.
func (w *Windows) OpenGallery(slug, folder string) (string, error) {
	return w.showGallery(slug, folder, w.selectWindow)
}

// OpenGalleryInView shares the tab, leaving the choice to the caller.
func (w *Windows) OpenGalleryInView(slug, folder string, show func(string) error) (string, error) {
	return w.showGallery(slug, folder, func(_ *SessionState, id string) error { return show(id) })
}

func (w *Windows) showGallery(slug, folder string, choose func(*SessionState, string) error) (string, error) {
	owner := w.sessions.BySlug(slug)
	if owner == nil {
		return "", UnknownSession(slug)
	}
	w.sourceMu.Lock()
	defer w.sourceMu.Unlock()
	files, err := status.GalleryFiles(owner.Root(), folder)
	if err != nil {
		return "", err
	}
	opts := workbench.WindowOptions{
		Kind: workbench.KindDocument, Label: status.GalleryName(folder), Format: workbench.FormatAssets,
		Assets: make([]workbench.AssetRef, len(files)),
	}
	for i, file := range files {
		opts.Assets[i].Source = file
	}
	if opts, err = admittedWindowOptions(owner, opts); err != nil {
		return "", err
	}
	opts.Gallery = folder
	old, replaces := w.showingGallery(owner, folder)
	if replaces && w.holdsAssets(old, opts.Assets) {
		return old, choose(owner, old)
	}
	id, err := w.spawn(owner, opts, false, false)
	if err != nil {
		return "", err
	}
	if err := choose(owner, id); err != nil {
		w.discard(id)
		return "", err
	}
	// A window caches a gallery's pictures by position, so changed files need a new tab.
	if replaces {
		w.discard(old)
	}
	return id, nil
}

// showingGallery finds the tab of a folder. Its source is empty, so showing never finds it.
func (r *registry) showingGallery(owner *SessionState, folder string) (string, bool) {
	r.mu.Lock()
	defer r.mu.Unlock()
	for id, window := range r.open {
		if window.session == owner && window.opts.Gallery == folder {
			return id, true
		}
	}
	return "", false
}

func (r *registry) holdsAssets(id string, assets []workbench.AssetRef) bool {
	var same bool
	_ = r.with(id, func(window *agentWindow) error {
		rendered, ok := window.document()
		same = ok && slices.Equal(rendered.assets, assets)
		return nil
	})
	return same
}

func assetManifest(refs []workbench.AssetRef, current int) string {
	var out strings.Builder
	for i, ref := range refs {
		fmt.Fprintf(&out, "%d. %s\n", i+1, ref.Source)
	}
	fmt.Fprintf(&out, currentAssetFormat, current, len(refs))
	return out.String()
}

func (r *registry) lookupGalleryAsset(token string, index int) (galleryAssetRef, bool) {
	if token == "" || index < 1 {
		return galleryAssetRef{}, false
	}
	var ref galleryAssetRef
	var found bool
	r.each(func(_ string, window *agentWindow) {
		if r.closed || window.session.admissionClosed() || found || window.asset != token || window.opts.Format != workbench.FormatAssets {
			return
		}
		doc, ok := window.document()
		if !ok || index > len(doc.assets) || window.session == nil || window.session.Root() == "" {
			return
		}
		ref, found = galleryAssetRef{root: window.session.Root(), source: doc.assets[index-1].Source}, true
	})
	return ref, found
}

func (r *registry) focusAsset(owner *SessionState, id string, index int, selects bool) (workbench.AssetSelection, error) {
	r.assetFocusMu.Lock()
	defer r.assetFocusMu.Unlock()
	var selected workbench.AssetSelection
	var doc Document
	err := r.with(id, func(window *agentWindow) error {
		if r.closed || owner.admissionClosed() || owner == nil || window.session != owner {
			return noSuchWindow(id)
		}
		rendered, ok := window.document()
		if !ok || window.opts.Format != workbench.FormatAssets {
			return ErrNotAssetGallery
		}
		if index < 1 || index > len(rendered.assets) {
			return fmt.Errorf(assetIndexErrorFormat, ErrAssetIndex, index, len(rendered.assets))
		}
		rendered.currentAsset = index
		rendered.assetRevision++
		if selects {
			r.chooseLocked(owner, id)
		}
		selected = workbench.AssetSelection{CurrentIndex: index, Count: len(rendered.assets), Revision: rendered.assetRevision}
		doc = documentFor(window)
		return nil
	})
	if err != nil {
		return workbench.AssetSelection{}, err
	}
	r.announce(owner)
	r.events.WindowContent(id, doc)
	return selected, nil
}
