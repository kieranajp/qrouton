package api

import (
	"context"
	"errors"
	"slices"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

const (
	// answerTimeout bounds a call that runs a tool on the client, such as a reveal.
	answerTimeout = 30 * time.Second
	// focusedTimeout is how long a chime waits to learn whether the window is watched.
	focusedTimeout = 500 * time.Millisecond
)

// Remote routes host calls to connected clients. The hub lock protects call
// numbering and the pending replies belonging to each stream.
type Remote struct {
	hub            *Hub
	last           uint64
	answerTimeout  time.Duration
	focusedTimeout time.Duration
}

type fileClient struct {
	remote *Remote
	ctx    context.Context
	stream *subscriber
}

var _ core.WorkbenchClient = (*Remote)(nil)
var _ core.FileClient = fileClient{}

// NewRemote is the client a core built over hub calls its clients through.
func NewRemote(hub *Hub) *Remote {
	return &Remote{hub: hub, answerTimeout: answerTimeout, focusedTimeout: focusedTimeout}
}

func (r *Remote) caller(ctx context.Context) fileClient {
	return fileClient{remote: r, ctx: ctx, stream: r.hub.streamFor(clientID(ctx))}
}

func (f fileClient) Supports(capability core.Capability) bool {
	return f.stream != nil && slices.Contains(f.stream.capabilities, string(capability)) &&
		f.remote.hub.streamFor(f.stream.client) == f.stream
}

func (r *Remote) Supports(capability core.Capability) bool {
	return r.newest(capability) != nil
}

func (r *Remote) newest(capability core.Capability) *subscriber {
	for _, id := range r.hub.advertising(capability) {
		if sub := r.hub.streamFor(id); sub != nil {
			return sub
		}
	}
	return nil
}

// Focused answers false when no client answers in time.
func (r *Remote) Focused() bool {
	req := &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Focused{Focused: &qroutonv1.FocusedCall{}}}
	answer, err := r.ask(context.Background(), r.newest(core.CapabilityWindow), req, r.focusedTimeout)
	return err == nil && !answer.GetUnavailable() && answer.Error == nil && answer.GetFocused()
}

func (r *Remote) Raise() {
	r.tell(core.CapabilityWindow, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Raise{Raise: &qroutonv1.RaiseCall{}}}, false)
}

// Notice shows text in the newest window.
func (r *Remote) Notice(text string) {
	r.tell(core.CapabilityWindow, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Notice{Notice: &qroutonv1.NoticeCall{Text: text}}}, false)
}

// Windows counts the windows with a live stream.
func (r *Remote) Windows() uint32 { return r.hub.windows() }

// Chime rings on every client that can, since an agent asking for attention
// belongs to no one client.
func (r *Remote) Chime(sessionRoot string) {
	r.tell(core.CapabilityChime, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Chime{Chime: &qroutonv1.ChimeCall{SessionRoot: []byte(sessionRoot)}}}, true)
}

func (f fileClient) Reveal(path string) error {
	return f.act(core.CapabilityReveal, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Reveal{Reveal: &qroutonv1.RevealCall{Path: []byte(path)}}})
}

func (f fileClient) OpenText(path string) error {
	return f.act(core.CapabilityOpenText, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_OpenText{OpenText: &qroutonv1.OpenTextCall{Path: []byte(path)}}})
}

func (f fileClient) CopyImage(path string) error {
	return f.act(core.CapabilityCopyImage, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_CopyImage{CopyImage: &qroutonv1.CopyImageCall{Path: []byte(path)}}})
}

func (f fileClient) CopyFile(path string) error {
	return f.act(core.CapabilityCopyFile, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_CopyFile{CopyFile: &qroutonv1.CopyFileCall{Path: []byte(path)}}})
}

func (f fileClient) act(capability core.Capability, req *qroutonv1.CapabilityRequest) error {
	if f.stream == nil {
		return ErrNoStream
	}
	if !slices.Contains(f.stream.capabilities, string(capability)) {
		return capability.Unsupported()
	}
	answer, err := f.remote.ask(f.ctx, f.stream, req, f.remote.answerTimeout)
	if err != nil {
		return err
	}
	if answer.GetUnavailable() {
		if answer.GetError() == "" {
			return capability.Unsupported()
		}
		return &refusal{text: answer.GetError(), sentinels: []error{capability.Unsupported()}}
	}
	if answer.Error != nil {
		return errors.New(answer.GetError())
	}
	return nil
}

func (r *Remote) tell(capability core.Capability, req *qroutonv1.CapabilityRequest, every bool) {
	for _, client := range r.hub.advertising(capability) {
		if r.hub.deliver(client, capabilityEvent(req)) && !every {
			return
		}
	}
}

// ask registers the reply and enqueues the request on the same stream before
// any answer, replacement or disconnection can get in between.
func (r *Remote) ask(ctx context.Context, sub *subscriber, req *qroutonv1.CapabilityRequest, timeout time.Duration) (*qroutonv1.CapabilityServiceAnswerRequest, error) {
	if err := ctx.Err(); err != nil {
		return nil, err
	}
	h := r.hub
	h.mu.Lock()
	if h.byID == nil {
		h.mu.Unlock()
		return nil, core.ErrShuttingDown
	}
	r.last++
	req.Id = r.last
	if !h.deliverLocked(sub, capabilityEvent(req)) {
		h.mu.Unlock()
		return nil, ErrNoStream
	}
	reply := make(chan *qroutonv1.CapabilityServiceAnswerRequest, 1)
	sub.pending[req.Id] = reply
	h.mu.Unlock()
	timer := time.NewTimer(timeout)
	defer timer.Stop()
	var err error
	select {
	case answer := <-reply:
		return answer, nil
	case <-timer.C:
		err = ErrNoAnswer
	case <-ctx.Done():
		err = ctx.Err()
	case <-sub.done:
		err = ErrNoStream
		if sub.reason == core.ErrShuttingDown {
			err = core.ErrShuttingDown
		}
	}
	// Honour a reply already accepted when the stream or deadline ended.
	h.mu.Lock()
	defer h.mu.Unlock()
	delete(sub.pending, req.Id)
	select {
	case answer := <-reply:
		return answer, nil
	default:
		return nil, err
	}
}

func (r *Remote) answer(client string, answer *qroutonv1.CapabilityServiceAnswerRequest) error {
	h := r.hub
	h.mu.Lock()
	defer h.mu.Unlock()
	sub := h.subs[client]
	if sub == nil || sub.pending[answer.GetId()] == nil {
		return ErrNoCall
	}
	reply := sub.pending[answer.GetId()]
	delete(sub.pending, answer.GetId())
	reply <- answer
	return nil
}

func (r *Remote) close(reason error) {
	h := r.hub
	h.mu.Lock()
	defer h.mu.Unlock()
	for _, known := range h.byID {
		if known.expiry != nil {
			known.expiry.Stop()
		}
	}
	h.byID, h.closed = nil, reason
	for _, sub := range h.subs {
		sub.end(reason)
	}
	clear(h.subs)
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
