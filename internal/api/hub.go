package api

import (
	"sync"
	"sync/atomic"

	"google.golang.org/protobuf/proto"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/randomid"
	"github.com/kieranajp/qrouton/internal/status"
)

const (
	backlogSize   = 1024
	backlogBytes  = 16 << 20
	queueSize     = 4096
	queueBytes    = 32 << 20
	coalesceLimit = 64 << 10
)

// Hub numbers every core event and fans it out to each subscriber's queue.
// Terminal events stay out of the backlog: a terminal resumes by offset.
type Hub struct {
	host                                  string
	offerWindow, offerTicket, draftWindow string
	draft                                 *qroutonv1.AssemblySeed
	creating                              bool
	endDraft                              func(uint64)
	// follower is the client whose view host launches navigate. It keeps the
	// place until its id expires.
	follower string
	// adopted makes the follower's session the host's, once a new one takes over.
	adopted      func()
	adopting     sync.WaitGroup
	cachedChrome map[string]*qroutonv1.ChromeFields
	cachedTabs   map[string]*qroutonv1.Surfaces
	cachedTrees  map[string]*qroutonv1.AgentTreeChanged
	choices      map[string]uint64
	tabOwners    map[string]string
	clients
	seq     uint64
	backlog []backlogged
	held    int
	// evicted is the newest sequence number the backlog no longer holds.
	evicted  uint64
	subs     map[string]*subscriber
	controls map[string]*control
}

type backlogged struct {
	view   *string
	owner  string
	choice uint64
	event  *qroutonv1.Event
	size   int
}

type subscriber struct {
	*viewState
	follow       bool
	queued       atomic.Int64
	attached     map[string]*feed
	capabilities []string
	client       string
	queue        chan *qroutonv1.Event
	done         chan struct{}
	reason       error
	pending      map[uint64]chan *qroutonv1.CapabilityServiceAnswerRequest
}

var _ core.Events = (*Hub)(nil)

func NewHub() *Hub {
	h := &Hub{
		controls:     map[string]*control{},
		cachedChrome: map[string]*qroutonv1.ChromeFields{},
		cachedTabs:   map[string]*qroutonv1.Surfaces{},
		cachedTrees:  map[string]*qroutonv1.AgentTreeChanged{},
		choices:      map[string]uint64{},
		tabOwners:    map[string]string{},
		clients:      clients{instance: randomid.Hex(16), byID: map[string]*client{}},
		subs:         map[string]*subscriber{},
	}
	h.expiredLocked = func(id string) {
		if h.draftWindow == id && !h.creating && h.draft != nil && h.draft.Ticket == "" {
			h.finishDraftLocked()
		}
		h.releaseExpiredLocked(id)
		h.leaveLocked(id)
	}
	return h
}

func (h *Hub) publish(event *qroutonv1.Event) { h.publishItem(backlogged{event: event}) }

func (h *Hub) publishItem(item backlogged) {
	event := item.event
	validStrings(event.ProtoReflect())
	id := event.GetTerminalOutput().GetTerminalId()
	if exit := event.GetTerminalExit(); exit != nil {
		id = exit.GetTerminalId()
	}
	terminal := id != ""
	if !terminal {
		item.size = proto.Size(event)
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	h.seq++
	event.Seq = h.seq
	if !terminal {
		h.rememberLocked(&item)
		h.backlog = append(h.backlog, item)
		h.held += item.size
		for len(h.backlog) > backlogSize || h.held > backlogBytes {
			h.evicted = h.backlog[0].event.Seq
			h.held -= h.backlog[0].size
			h.backlog = h.backlog[1:]
		}
	}
	for _, sub := range h.subs {
		if terminal {
			if f := sub.attached[id]; f != nil {
				h.sendLocked(f, event)
			}
			continue
		}
		if projected := sub.project(item); projected != nil {
			h.enqueueLocked(sub, projected)
		}
	}
}

// deliver numbers an event for one client's current stream.
func (h *Hub) deliver(client string, event *qroutonv1.Event) bool {
	validStrings(event.ProtoReflect())
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.deliverLocked(h.subs[client], event)
}

func (h *Hub) deliverLocked(sub *subscriber, event *qroutonv1.Event) bool {
	if sub == nil || h.subs[sub.client] != sub {
		return false
	}
	h.seq++
	event.Seq = h.seq
	return h.enqueueLocked(sub, event)
}

func (h *Hub) enqueueLocked(sub *subscriber, event *qroutonv1.Event) bool {
	if sub.queued.Add(int64(proto.Size(event))) > queueBytes {
		h.dropLocked(sub, ErrSubscriberBehind)
		return false
	}
	select {
	case sub.queue <- event:
		return true
	default:
		h.dropLocked(sub, ErrSubscriberBehind)
		return false
	}
}

// opensAt is the scale a client's page starts from, which its first zoom steps off.
func (h *Hub) opensAt(client string, scale int) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if known := h.byID[client]; known != nil && known.scale == 0 {
		known.scale = scale
	}
}

func (h *Hub) subscribe(client string, after uint64) (*subscriber, []*qroutonv1.Event, *qroutonv1.Event, uint64) {
	return h.subscribeView(client, &qroutonv1.SubscribeRequest{AfterSeq: after})
}

// subscribe registers a queue and, under the same lock, takes what it missed
// after after, so nothing falls between the backlog and the queue. now is the
// last seq the queue will not carry.
func (h *Hub) subscribeView(client string, req *qroutonv1.SubscribeRequest) (sub *subscriber, missed []*qroutonv1.Event, resync *qroutonv1.Event, now uint64) {
	after := req.GetAfterSeq()
	h.mu.Lock()
	defer h.mu.Unlock()
	known := h.byID[client]
	if known == nil {
		return nil, nil, nil, 0
	}
	if known.expiry != nil {
		known.expiry.Stop()
		known.expiry = nil
	}
	if old := h.subs[client]; old != nil {
		old.end(ErrStreamReplaced)
	}
	sub = &subscriber{attached: map[string]*feed{}, client: client, capabilities: known.capabilities, queue: make(chan *qroutonv1.Event, queueSize), done: make(chan struct{}),
		pending: map[uint64]chan *qroutonv1.CapabilityServiceAnswerRequest{}}
	h.subs[client] = sub
	if req.Session != nil || known.view {
		returning := known.view
		known.view = true
		sub.viewState = &known.viewState
		if req.Session != nil && !sub.moved {
			sub.slug = req.GetSession()
		}
		sub.moved = false
		known.wantsHost = req.GetFollowHost()
		if known.wantsHost && h.follower == "" && returning {
			h.followLocked(sub)
		} else if known.wantsHost && h.follower == "" {
			h.follower = client
		}
		if h.follower == client && !sub.follow {
			if known.wantsHost {
				sub.follow, sub.slug = true, h.host
			} else {
				h.handOnLocked()
			}
		}
	}
	switch {
	case after == 0 || after == h.seq:
	case after > h.seq || after < h.evicted:
		resync = &qroutonv1.Event{Seq: h.seq, Payload: &qroutonv1.Event_Resync{Resync: &qroutonv1.Resync{}}}
	default:
		for _, held := range h.backlog {
			if held.event.Seq > after {
				if ev := sub.project(held); ev != nil {
					missed = append(missed, ev)
				}
			}
		}
	}
	return sub, missed, resync, h.seq
}

func (h *Hub) streamFor(client string) *subscriber {
	h.mu.Lock()
	defer h.mu.Unlock()
	return h.subs[client]
}

func (s *subscriber) end(reason error) {
	s.pending = nil
	for _, f := range s.attached {
		f.stop()
	}
	s.reason = reason
	close(s.done)
}

func (s *subscriber) forget(id string) {
	if f := s.attached[id]; f != nil {
		f.stop()
		delete(s.attached, id)
	}
}

func (h *Hub) dropLocked(sub *subscriber, reason error) {
	if h.subs[sub.client] != sub {
		return
	}
	delete(h.subs, sub.client)
	sub.end(reason)
	h.expireLocked(sub.client)
	if h.draftWindow == sub.client && !h.creating && h.draft != nil && h.draft.Ticket != "" {
		h.recoverDraftLocked()
	} else if h.offerWindow == sub.client && h.offerTicket != "" {
		h.offerLocked(h.offerTicket)
	}
}

func (h *Hub) unsubscribe(sub *subscriber) {
	h.mu.Lock()
	defer h.mu.Unlock()
	h.dropLocked(sub, ErrNoStream)
}

func (h *Hub) Ollama(s core.OllamaStatus) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_Ollama{Ollama: ollamaStatus(s)}})
}

func (h *Hub) Dashboard(s core.DashboardStatus) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_Dashboard{Dashboard: dashboardStatus(s)}})
}

func (h *Hub) Chrome(f status.Fields) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_Chrome{Chrome: chromeFields(f)}})
}

func (h *Hub) AgentTree(slug string, tree status.AgentTree) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_AgentTree{AgentTree: &qroutonv1.AgentTreeChanged{Slug: slug, Tree: agentTree(tree)}}})
}

func (h *Hub) WindowsOpened(s core.Surfaces) {
	h.publishItem(backlogged{event: &qroutonv1.Event{Payload: &qroutonv1.Event_WindowsOpened{WindowsOpened: surfaces(s)}}, choice: s.Choice})
}

func (h *Hub) WindowContent(id string, doc core.Document) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_WindowContent{WindowContent: &qroutonv1.WindowContent{Id: id, Document: document(doc)}}})
}

func (h *Hub) WindowDiagram(id string, diagram core.RenderedDiagram) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_WindowDiagram{WindowDiagram: &qroutonv1.WindowDiagram{Id: id, Diagram: renderedDiagram(diagram)}}})
}

func (h *Hub) TerminalOutput(kind core.TerminalKind, id string, out core.Output) {
	h.publish(h.output(kind, id, out))
}

func (h *Hub) TerminalExit(kind core.TerminalKind, id string, code int) {
	h.publish(h.exit(kind, id, code))
}

func (h *Hub) exit(kind core.TerminalKind, id string, code int) *qroutonv1.Event {
	return &qroutonv1.Event{Payload: &qroutonv1.Event_TerminalExit{TerminalExit: &qroutonv1.TerminalExit{Lifetime: h.lifetime(id), TerminalId: id, Kind: terminalKind(kind), Code: int32(code)}}}
}

func (h *Hub) RepositoryRefresh(e core.RefreshEvent) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_RepositoryRefresh{RepositoryRefresh: repositoryRefresh(e)}})
}

func (h *Hub) AssemblyProgress(e core.ProgressEvent) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_AssemblyProgress{AssemblyProgress: assemblyProgress(e)}})
}

func (h *Hub) AssemblyRequested(ticket string, pending func() string) {
	if pending == nil {
		h.publish(ticketEvent(ticket))
		return
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	if pending() == ticket {
		h.offerLocked(ticket)
	}
}

func (h *Hub) OrgsChanged(orgs []string) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_OrgsChanged{OrgsChanged: &qroutonv1.OrgsChanged{Orgs: orgs}}})
}

func (h *Hub) UIScale(scale int) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_UiScale{UiScale: &qroutonv1.UIScaleChanged{Scale: int32(scale)}}})
}

func (h *Hub) Update(s core.UpdateState) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_Update{Update: updateState(s)}})
}

func (h *Hub) TerminalRetired(id string) {
	h.mu.Lock()
	defer h.mu.Unlock()
	delete(h.controls, id)
	for _, sub := range h.subs {
		sub.forget(id)
	}
}
