package api

import (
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
	coalesceLimit = 64 << 10
)

// Hub numbers every core event and fans it out to each subscriber's queue.
// Terminal events stay out of the backlog: a terminal resumes by offset.
type Hub struct {
	clients
	seq     uint64
	backlog []backlogged
	held    int
	// evicted is the newest sequence number the backlog no longer holds.
	evicted uint64
	subs    map[string]*subscriber
}

type backlogged struct {
	event *qroutonv1.Event
	size  int
}

type subscriber struct {
	capabilities []string
	client       string
	queue        chan *qroutonv1.Event
	done         chan struct{}
	reason       error
	pending      map[uint64]chan *qroutonv1.CapabilityServiceAnswerRequest
}

var _ core.Events = (*Hub)(nil)

func NewHub() *Hub {
	return &Hub{
		clients: clients{instance: randomid.Hex(16), byID: map[string]*client{}},
		subs:    map[string]*subscriber{},
	}
}

func (h *Hub) publish(event *qroutonv1.Event) {
	validStrings(event.ProtoReflect())
	terminal := event.GetTerminalOutput() != nil || event.GetTerminalExit() != nil
	size := 0
	if !terminal {
		size = proto.Size(event)
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	h.seq++
	event.Seq = h.seq
	if !terminal {
		h.backlog = append(h.backlog, backlogged{event: event, size: size})
		h.held += size
		for len(h.backlog) > backlogSize || h.held > backlogBytes {
			h.evicted = h.backlog[0].event.Seq
			h.held -= h.backlog[0].size
			h.backlog = h.backlog[1:]
		}
	}
	for _, sub := range h.subs {
		h.enqueueLocked(sub, event)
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
	select {
	case sub.queue <- event:
		return true
	default:
		h.dropLocked(sub, ErrSubscriberBehind)
		return false
	}
}

// subscribe registers a queue and, under the same lock, takes what it missed
// after after, so nothing falls between the backlog and the queue. now is the
// last seq the queue will not carry.
func (h *Hub) subscribe(client string, after uint64) (sub *subscriber, missed []*qroutonv1.Event, resync *qroutonv1.Event, now uint64) {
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
	sub = &subscriber{client: client, capabilities: known.capabilities, queue: make(chan *qroutonv1.Event, queueSize), done: make(chan struct{}),
		pending: map[uint64]chan *qroutonv1.CapabilityServiceAnswerRequest{}}
	h.subs[client] = sub
	switch {
	case after == 0 || after == h.seq:
	case after > h.seq || after < h.evicted:
		resync = &qroutonv1.Event{Seq: h.seq, Payload: &qroutonv1.Event_Resync{Resync: &qroutonv1.Resync{}}}
	default:
		for _, held := range h.backlog {
			if held.event.Seq > after {
				missed = append(missed, held.event)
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
	s.reason = reason
	close(s.done)
}

func (h *Hub) dropLocked(sub *subscriber, reason error) {
	if h.subs[sub.client] != sub {
		return
	}
	delete(h.subs, sub.client)
	sub.end(reason)
	h.expireLocked(sub.client)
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
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_WindowsOpened{WindowsOpened: surfaces(s)}})
}

func (h *Hub) WindowContent(id string, doc core.Document) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_WindowContent{WindowContent: &qroutonv1.WindowContent{Id: id, Document: document(doc)}}})
}

func (h *Hub) WindowDiagram(id string, diagram core.RenderedDiagram) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_WindowDiagram{WindowDiagram: &qroutonv1.WindowDiagram{Id: id, Diagram: renderedDiagram(diagram)}}})
}

func (h *Hub) TerminalOutput(kind core.TerminalKind, id string, out core.Output) {
	h.publish(terminalOutput(kind, id, out))
}

func (h *Hub) TerminalExit(kind core.TerminalKind, id string, code int) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_TerminalExit{TerminalExit: &qroutonv1.TerminalExit{TerminalId: id, Kind: terminalKind(kind), Code: int32(code)}}})
}

func (h *Hub) RepositoryRefresh(e core.RefreshEvent) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_RepositoryRefresh{RepositoryRefresh: repositoryRefresh(e)}})
}

func (h *Hub) AssemblyProgress(e core.ProgressEvent) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_AssemblyProgress{AssemblyProgress: assemblyProgress(e)}})
}

func (h *Hub) AssemblyRequested(ticket string) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_AssemblyRequested{AssemblyRequested: &qroutonv1.AssemblyRequested{Ticket: ticket}}})
}

func (h *Hub) OrgsChanged(orgs []string) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_OrgsChanged{OrgsChanged: &qroutonv1.OrgsChanged{Orgs: orgs}}})
}

func (h *Hub) UIScale(scale int) {
	h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_UiScale{UiScale: &qroutonv1.UIScaleChanged{Scale: int32(scale)}}})
}
