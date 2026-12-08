package api

import (
	"context"
	"errors"
	"sync"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"google.golang.org/protobuf/proto"
)

const (
	// answerTimeout bounds a call that runs a tool on the client, such as a reveal.
	answerTimeout = 30 * time.Second
	// focusedTimeout is how long a chime waits to learn whether the window is watched.
	focusedTimeout = 500 * time.Millisecond
)

// Remote is the core's Client over the event stream. Each call is a
// CapabilityRequest on the stream of the newest client that advertised it, and
// CapabilityService.Answer carries a reply back. A chime goes to every such client.
type Remote struct {
	hub     *Hub
	clients *clients

	mu      sync.Mutex
	last    uint64
	pending map[uint64]*pendingCall
	closed  bool
	done    chan struct{}

	answerTimeout  time.Duration
	focusedTimeout time.Duration
}

type pendingCall struct {
	client string
	reply  chan *qroutonv1.CapabilityServiceAnswerRequest
}

var _ core.Client = (*Remote)(nil)

// NewRemote is the client a core built over hub calls its clients through.
func NewRemote(hub *Hub) *Remote {
	return &Remote{
		hub:            hub,
		clients:        newClients(),
		pending:        map[uint64]*pendingCall{},
		done:           make(chan struct{}),
		answerTimeout:  answerTimeout,
		focusedTimeout: focusedTimeout,
	}
}

// Supports answers from what the clients with a live stream advertised in
// Hello, the same clients a call is routed to.
func (r *Remote) Supports(capability core.Capability) bool {
	for _, client := range r.clients.advertising(capability) {
		if r.hub.live(client) {
			return true
		}
	}
	return false
}

// Focused answers false when no client answers in time.
func (r *Remote) Focused() bool {
	answer, err := r.ask(core.CapabilityWindow, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Focused{Focused: &qroutonv1.FocusedCall{}}}, r.focusedTimeout)
	return err == nil && answer.GetFocused()
}

func (r *Remote) Raise() {
	r.tell(core.CapabilityWindow, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Raise{Raise: &qroutonv1.RaiseCall{}}}, false)
}

func (r *Remote) SessionShown(root string) {
	r.tell(core.CapabilityWindow, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_SessionShown{SessionShown: &qroutonv1.SessionShownCall{Root: []byte(root)}}}, false)
}

// Chime rings on every client that can, since an agent asking for attention
// belongs to no one client.
func (r *Remote) Chime(sessionRoot string) {
	r.tell(core.CapabilityChime, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Chime{Chime: &qroutonv1.ChimeCall{SessionRoot: []byte(sessionRoot)}}}, true)
}

func (r *Remote) Reveal(path string) error {
	return r.act(core.CapabilityReveal, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Reveal{Reveal: &qroutonv1.RevealCall{Path: []byte(path)}}})
}

func (r *Remote) OpenText(path string) error {
	return r.act(core.CapabilityOpenText, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_OpenText{OpenText: &qroutonv1.OpenTextCall{Path: []byte(path)}}})
}

func (r *Remote) CopyImage(path string) error {
	return r.act(core.CapabilityCopyImage, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_CopyImage{CopyImage: &qroutonv1.CopyImageCall{Path: []byte(path)}}})
}

func (r *Remote) CopyFile(path string) error {
	return r.act(core.CapabilityCopyFile, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_CopyFile{CopyFile: &qroutonv1.CopyFileCall{Path: []byte(path)}}})
}

func (r *Remote) act(capability core.Capability, req *qroutonv1.CapabilityRequest) error {
	answer, err := r.ask(capability, req, r.answerTimeout)
	if err != nil {
		return err
	}
	if answer.Error == nil {
		return nil
	}
	if answer.GetUnavailable() {
		return core.Unavailable(answer.GetError())
	}
	return errors.New(answer.GetError())
}

// tell sends a call that takes no answer, to the newest client with a live
// stream, or to every one when every is set.
func (r *Remote) tell(capability core.Capability, req *qroutonv1.CapabilityRequest, every bool) {
	if r.isClosed() {
		return
	}
	for _, client := range r.clients.advertising(capability) {
		if r.hub.deliver(client, capabilityEvent(req)) && !every {
			return
		}
	}
}

// ask sends req to the newest client with a live stream that advertised
// capability, and waits for its answer until timeout or Close.
func (r *Remote) ask(capability core.Capability, req *qroutonv1.CapabilityRequest, timeout time.Duration) (*qroutonv1.CapabilityServiceAnswerRequest, error) {
	call := &pendingCall{reply: make(chan *qroutonv1.CapabilityServiceAnswerRequest, 1)}
	r.mu.Lock()
	if r.closed {
		r.mu.Unlock()
		return nil, core.ErrShuttingDown
	}
	r.last++
	id := r.last
	r.pending[id] = call
	r.mu.Unlock()
	defer r.forget(id)

	req = proto.CloneOf(req)
	req.Id = id
	if err := r.route(capability, call, req); err != nil {
		return nil, err
	}
	timer := time.NewTimer(timeout)
	defer timer.Stop()
	select {
	case answer := <-call.reply:
		return answer, nil
	case <-timer.C:
		return nil, ErrNoAnswer
	case <-r.done:
		return nil, core.ErrShuttingDown
	}
}

// route names each candidate as the call's client before it delivers, so an
// answer that comes back at once finds it.
func (r *Remote) route(capability core.Capability, call *pendingCall, req *qroutonv1.CapabilityRequest) error {
	candidates := r.clients.advertising(capability)
	for _, client := range candidates {
		r.mu.Lock()
		call.client = client
		r.mu.Unlock()
		if r.hub.deliver(client, capabilityEvent(req)) {
			return nil
		}
	}
	if len(candidates) == 0 {
		return capability.Unsupported()
	}
	return ErrNoStream
}

func (r *Remote) forget(id uint64) {
	r.mu.Lock()
	defer r.mu.Unlock()
	delete(r.pending, id)
}

// answer hands a reply to the call waiting on it. Only the client the call
// went to may answer, and only once.
func (r *Remote) answer(client string, answer *qroutonv1.CapabilityServiceAnswerRequest) error {
	r.mu.Lock()
	defer r.mu.Unlock()
	call, ok := r.pending[answer.GetId()]
	if !ok || call.client != client {
		return ErrNoCall
	}
	delete(r.pending, answer.GetId())
	call.reply <- answer
	return nil
}

func (r *Remote) isClosed() bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.closed
}

// close fails every waiting call and every later one, so no handler waits on
// a client once the server is stopping.
func (r *Remote) close() {
	r.mu.Lock()
	defer r.mu.Unlock()
	if !r.closed {
		r.closed = true
		close(r.done)
	}
}

// capabilityEvent is a fresh event each time, since the hub numbers what it delivers.
func capabilityEvent(req *qroutonv1.CapabilityRequest) *qroutonv1.Event {
	return &qroutonv1.Event{Payload: &qroutonv1.Event_CapabilityRequest{CapabilityRequest: req}}
}

type capabilityService struct {
	qroutonv1.UnimplementedCapabilityServiceServer
	remote *Remote
}

func (c *capabilityService) Answer(ctx context.Context, req *qroutonv1.CapabilityServiceAnswerRequest) (*qroutonv1.CapabilityServiceAnswerResponse, error) {
	if err := c.remote.answer(clientID(ctx), req); err != nil {
		return nil, err
	}
	return &qroutonv1.CapabilityServiceAnswerResponse{}, nil
}
