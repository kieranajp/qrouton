package api

import (
	"context"
	"path/filepath"
	"slices"
	"sync"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/status"
	"google.golang.org/protobuf/proto"
)

// A client's place, tab choices and scale live until its id expires.
func (h *Hub) target(ctx context.Context) (string, bool) {
	h.mu.Lock()
	defer h.mu.Unlock()
	id := clientID(ctx)
	known := h.byID[id]
	if known == nil || !known.view {
		return "", false
	}
	if h.follower == id && h.subs[id] == nil {
		return h.host, true
	}
	return known.slug, true
}

// leaveLocked passes on the host when the client that followed it expires.
func (h *Hub) leaveLocked(id string) {
	if h.follower == id {
		h.handOnLocked()
	}
}

// handOnLocked picks the longest-standing window that wants the host. It stays
// on its own session, which becomes the host's.
func (h *Hub) handOnLocked() {
	h.follower = ""
	var next *subscriber
	for _, sub := range h.subs {
		if h.byID[sub.client].wantsHost && (next == nil || h.byID[sub.client].hello < h.byID[next.client].hello) {
			next = sub
		}
	}
	if next == nil {
		return
	}
	h.followLocked(next)
}

// followLocked lets a window already in use follow the host from the session it shows.
func (h *Hub) followLocked(sub *subscriber) {
	h.follower, sub.follow = sub.client, true
	if h.adopted != nil {
		h.adopting.Go(h.adopted)
	}
}

// followed is the session the following window shows.
func (h *Hub) followed() (string, bool) {
	h.mu.Lock()
	defer h.mu.Unlock()
	sub := h.subs[h.follower]
	if sub == nil {
		return "", false
	}
	return sub.slug, true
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

// FocusedOn waits for every client it asked, so nothing it started outlives it.
func (r *Remote) FocusedOn(ctx context.Context, slug string, host bool) bool {
	h := r.hub
	h.mu.Lock()
	var watching []*subscriber
	for _, sub := range h.subs {
		if sub.watches(slug, host) && slices.Contains(sub.capabilities, string(core.CapabilityWindow)) {
			watching = append(watching, sub)
		}
	}
	h.mu.Unlock()
	var asked sync.WaitGroup
	defer asked.Wait()
	ctx, cancel := context.WithTimeout(ctx, r.focusedTimeout)
	defer cancel()
	replies := make(chan bool, len(watching))
	for _, sub := range watching {
		asked.Go(func() {
			req := &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Focused{Focused: &qroutonv1.FocusedCall{}}}
			answer, err := r.ask(ctx, sub, req, r.focusedTimeout)
			h.mu.Lock()
			focused := err == nil && answer.Error == nil && !answer.GetUnavailable() && answer.GetFocused() && h.subs[sub.client] == sub && sub.watches(slug, host)
			h.mu.Unlock()
			replies <- focused
		})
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
	known := h.byID[id]
	if known == nil || !known.view || h.follower == id {
		return nil
	}
	return func(state *core.SessionState) {
		h.mu.Lock()
		defer h.mu.Unlock()
		if h.byID[id] != known {
			return
		}
		if sub := h.subs[id]; sub != nil {
			h.navigateLocked(sub, state.Slug(), state.Root())
			return
		}
		known.slug, known.moved = state.Slug(), true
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
		h.deliverLocked(sub, &qroutonv1.Event{Payload: &qroutonv1.Event_WindowsOpened{WindowsOpened: sub.tabs(tabs, h.choices[slug])}})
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
	var legacy *subscriber
	for _, sub := range h.subs {
		if sub.follow {
			h.navigateLocked(sub, slug, root)
		}
		if sub.viewState == nil && slices.Contains(sub.capabilities, string(core.CapabilityWindow)) && (legacy == nil || h.byID[sub.client].hello > h.byID[legacy.client].hello) {
			legacy = sub
		}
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
	h.cacheTabsLocked(&qroutonv1.Surfaces{Session: slug}, h.choices[slug])
	delete(h.cachedTabs, slug)
	delete(h.choices, slug)
	if replacing {
		return
	}
	for id, known := range h.byID {
		if !known.view || h.follower == id || known.slug != slug {
			continue
		}
		if sub := h.subs[id]; sub != nil {
			h.navigateLocked(sub, "", "")
		} else {
			known.slug, known.moved = "", true
		}
	}
}

func (h *Hub) WatchedChrome(slug string, f status.Fields) {
	h.publishItem(backlogged{event: &qroutonv1.Event{Payload: &qroutonv1.Event_Chrome{Chrome: chromeFields(f)}}, view: &slug})
}

func (h *Hub) cacheTabsLocked(s *qroutonv1.Surfaces, choice uint64) {
	slug := s.GetSession()
	for _, tab := range h.cachedTabs[slug].GetTabs() {
		delete(h.tabOwners, tab.GetId())
	}
	for _, tab := range s.GetTabs() {
		h.tabOwners[tab.GetId()] = slug
	}
	for _, known := range h.byID {
		known.viewState.forgetTabs(h.cachedTabs[slug], s)
		for id := range known.aims {
			if _, ok := h.tabOwners[id]; !ok {
				delete(known.aims, id)
			}
		}
	}
	h.cachedTabs[slug], h.choices[slug] = s, choice
}

// Scope document events at publication. A tab may have closed before replay.
func (h *Hub) rememberLocked(item *backlogged) {
	switch p := item.event.GetPayload().(type) {
	case *qroutonv1.Event_Chrome:
		if item.view != nil {
			h.cachedChrome[*item.view] = p.Chrome
		}
	case *qroutonv1.Event_WindowsOpened:
		h.cacheTabsLocked(p.WindowsOpened, item.choice)
	case *qroutonv1.Event_AgentTree:
		h.cachedTrees[p.AgentTree.GetSlug()] = p.AgentTree
	case *qroutonv1.Event_UiScale:
		if known := h.byID[h.follower]; known != nil {
			known.scale = int(p.UiScale.GetScale())
		}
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
		return &qroutonv1.Event{Seq: event.GetSeq(), Payload: &qroutonv1.Event_WindowsOpened{WindowsOpened: s.tabs(p.WindowsOpened, item.choice)}}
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
		known := h.byID[sub.client]
		known.view, known.wantsHost = true, false
		sub.viewState, sub.follow = &known.viewState, false
		sub.slug = req.GetSession()
		h.leaveLocked(sub.client)
	}
	slug := h.host
	if sub.viewState != nil {
		slug = sub.slug
	}
	snap := &qroutonv1.EventServiceSnapshotResponse{Seq: h.seq, Chrome: h.cachedChrome[slug], Tree: h.cachedTrees[slug].GetTree()}
	if tabs := h.cachedTabs[slug]; tabs != nil {
		snap.Surfaces = sub.tabs(tabs, h.choices[slug])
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
			tabs := e.core.Windows.Surfaces(slug)
			snap.Surfaces = h.projectTabs(ctx, surfaces(tabs), tabs.Choice)
		}
		if snap.Tree == nil {
			snap.Tree = agentTree(e.core.Chrome.AgentTree(slug))
		}
	}
	return proto.CloneOf(snap), nil
}
