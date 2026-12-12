package api

import (
	"context"
	"path/filepath"
	"slices"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/status"
	"google.golang.org/protobuf/proto"
)

// The stream owns its interest. Tab choices and scale live until the id expires.
func (h *Hub) target(ctx context.Context) (string, bool) {
	h.mu.Lock()
	defer h.mu.Unlock()
	id := clientID(ctx)
	if sub := h.subs[id]; sub != nil {
		return sub.slug, sub.viewState != nil
	}
	known := h.byID[id]
	return "", known != nil && known.view
}

func (h *Hub) isView(ctx context.Context) bool {
	_, ok := h.target(ctx)
	return ok
}

func (r *Remote) Interests() []string {
	h := r.hub
	h.mu.Lock()
	defer h.mu.Unlock()
	var slugs []string
	for _, sub := range h.subs {
		if sub.viewState != nil {
			slugs = append(slugs, sub.slug)
		}
	}
	return slugs
}

func (r *Remote) FocusedOn(slug string, host bool) bool {
	h := r.hub
	h.mu.Lock()
	var watching []*subscriber
	for _, sub := range h.subs {
		if sub.watches(slug, host) && slices.Contains(sub.capabilities, string(core.CapabilityWindow)) {
			watching = append(watching, sub)
		}
	}
	h.mu.Unlock()
	ctx, cancel := context.WithTimeout(context.Background(), r.focusedTimeout)
	defer cancel()
	replies := make(chan bool, len(watching))
	for _, sub := range watching {
		go func() {
			req := &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Focused{Focused: &qroutonv1.FocusedCall{}}}
			answer, err := r.ask(ctx, sub, req, r.focusedTimeout)
			h.mu.Lock()
			focused := err == nil && answer.Error == nil && !answer.GetUnavailable() && answer.GetFocused() && h.subs[sub.client] == sub && sub.watches(slug, host)
			h.mu.Unlock()
			replies <- focused
		}()
	}
	for range watching {
		select {
		case yes := <-replies:
			if yes {
				return true
			}
		case <-ctx.Done():
			return false
		}
	}
	return false
}

func (s *subscriber) watches(slug string, host bool) bool {
	if s.viewState == nil {
		return host
	}
	return s.slug == slug
}

func (h *Hub) present(ctx context.Context) core.SessionView {
	h.mu.Lock()
	defer h.mu.Unlock()
	id := clientID(ctx)
	sub := h.subs[id]
	if sub == nil {
		if c := h.byID[id]; c != nil && c.view {
			return func(*core.SessionState) {}
		}
		return nil
	}
	if sub.viewState == nil || sub.follow {
		return nil
	}
	return func(state *core.SessionState) {
		h.mu.Lock()
		defer h.mu.Unlock()
		if h.subs[id] == sub {
			h.navigateLocked(sub, state.Slug(), state.Root())
		}
	}
}

func (h *Hub) navigateLocked(sub *subscriber, slug, root string) {
	sub.slug = slug
	if slices.Contains(sub.capabilities, string(core.CapabilityWindow)) {
		h.deliverLocked(sub, shownEvent(root))
	}
	if fields := h.cachedChrome[slug]; fields != nil {
		h.deliverLocked(sub, &qroutonv1.Event{Payload: &qroutonv1.Event_Chrome{Chrome: fields}})
	}
	if tabs := h.cachedTabs[slug]; tabs != nil {
		h.deliverLocked(sub, &qroutonv1.Event{Payload: &qroutonv1.Event_WindowsOpened{WindowsOpened: sub.tabs(tabs)}})
	}
	if tree := h.cachedTrees[slug]; tree != nil {
		h.deliverLocked(sub, &qroutonv1.Event{Payload: &qroutonv1.Event_AgentTree{AgentTree: tree}})
	}
}

func shownEvent(root string) *qroutonv1.Event {
	return capabilityEvent(&qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_SessionShown{SessionShown: &qroutonv1.SessionShownCall{Root: []byte(root)}}})
}

func (r *Remote) SessionShown(root string) {
	h := r.hub
	h.mu.Lock()
	defer h.mu.Unlock()
	slug := ""
	if root != "" {
		slug = filepath.Base(root)
	}
	h.host = slug
	var legacy, primary, next *subscriber
	for _, sub := range h.subs {
		if sub.follow {
			primary = sub
		} else if sub.wantsHost && (next == nil || h.byID[sub.client].hello > h.byID[next.client].hello) {
			next = sub
		}
		if sub.viewState == nil && slices.Contains(sub.capabilities, string(core.CapabilityWindow)) && (legacy == nil || h.byID[sub.client].hello > h.byID[legacy.client].hello) {
			legacy = sub
		}
	}
	if primary == nil {
		primary = next
	}
	if primary != nil {
		primary.follow = true
		h.navigateLocked(primary, slug, root)
	}
	if legacy != nil {
		h.deliverLocked(legacy, shownEvent(root))
	}
}

func (r *Remote) SessionClosed(slug string, replacing bool) {
	h := r.hub
	h.mu.Lock()
	defer h.mu.Unlock()
	delete(h.cachedChrome, slug)
	delete(h.cachedTrees, slug)
	h.cacheTabsLocked(&qroutonv1.Surfaces{Session: slug})
	delete(h.cachedTabs, slug)
	if replacing {
		return
	}
	for _, sub := range h.subs {
		if sub.viewState != nil && !sub.follow && sub.slug == slug {
			h.navigateLocked(sub, "", "")
		}
	}
}

func (h *Hub) WatchedChrome(slug string, f status.Fields) {
	h.publishFor(&qroutonv1.Event{Payload: &qroutonv1.Event_Chrome{Chrome: chromeFields(f)}}, &slug)
}

func (h *Hub) cacheTabsLocked(s *qroutonv1.Surfaces) {
	slug := s.GetSession()
	for _, tab := range h.cachedTabs[slug].GetTabs() {
		delete(h.tabOwners, tab.GetId())
	}
	for _, tab := range s.GetTabs() {
		h.tabOwners[tab.GetId()] = slug
	}
	for _, known := range h.byID {
		known.viewState.forgetTabs(s)
	}
	for _, sub := range h.subs {
		for id := range sub.aims {
			if _, ok := h.tabOwners[id]; !ok {
				delete(sub.aims, id)
			}
		}
	}
	h.cachedTabs[slug] = s
}

// Scope document events at publication. A tab may have closed before replay.
func (h *Hub) rememberLocked(item *backlogged) {
	switch p := item.event.GetPayload().(type) {
	case *qroutonv1.Event_Chrome:
		if item.view != nil {
			h.cachedChrome[*item.view] = p.Chrome
		}
	case *qroutonv1.Event_WindowsOpened:
		h.cacheTabsLocked(p.WindowsOpened)
	case *qroutonv1.Event_AgentTree:
		h.cachedTrees[p.AgentTree.GetSlug()] = p.AgentTree
	case *qroutonv1.Event_WindowContent:
		item.owner = h.tabOwners[p.WindowContent.GetId()]
	case *qroutonv1.Event_WindowDiagram:
		item.owner = h.tabOwners[p.WindowDiagram.GetId()]
	}
}

func (s *subscriber) project(item backlogged) *qroutonv1.Event {
	event := item.event
	if s.viewState == nil {
		if item.view != nil {
			return nil
		}
		return event
	}
	switch p := event.GetPayload().(type) {
	case *qroutonv1.Event_Chrome:
		if item.view == nil || *item.view != s.slug {
			return nil
		}
	case *qroutonv1.Event_WindowsOpened:
		if p.WindowsOpened.GetSession() != s.slug {
			return nil
		}
		return &qroutonv1.Event{Seq: event.GetSeq(), Payload: &qroutonv1.Event_WindowsOpened{WindowsOpened: s.tabs(p.WindowsOpened)}}
	case *qroutonv1.Event_AgentTree:
		if p.AgentTree.GetSlug() != s.slug {
			return nil
		}
	case *qroutonv1.Event_WindowContent:
		if item.owner == "" || item.owner != s.slug {
			return nil
		}
		id := p.WindowContent.GetId()
		doc := s.aimDocument(id, p.WindowContent.GetDocument())
		if doc != p.WindowContent.GetDocument() {
			return &qroutonv1.Event{Seq: event.GetSeq(), Payload: &qroutonv1.Event_WindowContent{WindowContent: &qroutonv1.WindowContent{Id: id, Document: doc}}}
		}
	case *qroutonv1.Event_WindowDiagram:
		if item.owner == "" || item.owner != s.slug {
			return nil
		}
	case *qroutonv1.Event_UiScale:
		if !s.follow {
			return nil
		}
	}
	return event
}

// Snapshot takes immutable projections and their watermark together. A first
// read can race the poll, so fill missing values outside the publication lock.
func (e *eventService) Snapshot(ctx context.Context, req *qroutonv1.EventServiceSnapshotRequest) (*qroutonv1.EventServiceSnapshotResponse, error) {
	h := e.hub
	if req.Session != nil && req.GetSession() != "" && e.core.Sessions.BySlug(req.GetSession()) == nil {
		return nil, core.UnknownSession(req.GetSession())
	}
	h.mu.Lock()
	sub := h.subs[clientID(ctx)]
	if sub == nil {
		h.mu.Unlock()
		return nil, ErrNoSubscriber
	}
	if req.Session != nil {
		sub.viewState = &h.byID[sub.client].viewState
		h.byID[sub.client].view = true
		sub.slug = req.GetSession()
		sub.wantsHost, sub.follow = false, false
	}
	slug := sub.slug
	if sub.viewState == nil {
		slug = h.host
	}
	snap := &qroutonv1.EventServiceSnapshotResponse{Seq: h.seq, Chrome: h.cachedChrome[slug], Tree: h.cachedTrees[slug].GetTree()}
	if tabs := h.cachedTabs[slug]; tabs != nil {
		snap.Surfaces = sub.tabs(tabs)
	}
	h.mu.Unlock()
	if req.Session != nil {
		e.core.Sessions.Touch()
	}
	if snap.Chrome == nil {
		snap.Chrome = chromeFields(e.core.Chrome.SnapshotFor(slug))
	}
	if slug != "" {
		if snap.Surfaces == nil {
			snap.Surfaces = h.projectTabs(ctx, surfaces(e.core.Windows.Surfaces(slug)))
		}
		if snap.Tree == nil {
			snap.Tree = agentTree(e.core.Chrome.AgentTree(slug))
		}
	}
	return proto.CloneOf(snap), nil
}
