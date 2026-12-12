package api

import (
	"context"
	"sync"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

// terminalService routes an id to the conversation it names, or else to a tab.
type terminalService struct {
	qroutonv1.UnimplementedTerminalServiceServer
	core *core.Core
	hub  *Hub
}

func (t *terminalService) conversation(id string) bool {
	_, ok := t.core.Sessions.ByTerminal(id)
	return ok
}

// Each control lasts as long as one terminal. The hub lock protects its
// fields. input serialises the grant check with PTY I/O, so a takeover waits
// for an old write without making the hub or any other terminal wait.
type control struct {
	input    sync.Mutex
	owner    string
	revision uint64
}

func (h *Hub) lifetime(id string) string { return h.instance + "/" + id }

func (c *control) generation(client string) uint64 {
	if c.owner == client {
		return c.revision
	}
	return 0
}

func (h *Hub) notifyLocked(sub *subscriber, id string, c *control) bool {
	change := &qroutonv1.TerminalControl{TerminalId: id, Lifetime: h.lifetime(id), Generation: c.generation(sub.client), Controlled: c.owner != "", Revision: c.revision}
	return h.deliverLocked(sub, &qroutonv1.Event{Payload: &qroutonv1.Event_TerminalControl{TerminalControl: change}})
}

func (h *Hub) transferLocked(id string, c *control, owner string) {
	if c.owner == owner {
		return
	}
	c.owner = owner
	c.revision++
	for _, sub := range h.subs {
		if sub.attached[id] {
			h.notifyLocked(sub, id, c)
		}
	}
}

func (h *Hub) releaseExpiredLocked(client string) {
	for id, c := range h.controls {
		if c.owner == client {
			h.transferLocked(id, c, "")
		}
	}
}

// Register the stream under the core's output lock. A racing byte either
// precedes the replay cut or goes to this stream, never both.
func (t *terminalService) Attach(ctx context.Context, req *qroutonv1.AttachRequest) (*qroutonv1.AttachResponse, error) {
	h, id := t.hub, req.GetTerminalId()
	if (req.FromOffset != nil || req.GetLifetime() != "") && req.GetLifetime() != h.lifetime(id) {
		return nil, ErrLifetime
	}
	sub := h.streamFor(clientID(ctx))
	if sub == nil {
		return nil, ErrNoSubscriber
	}
	kind, attach := core.TerminalTab, t.core.Windows.Attach
	if t.conversation(id) {
		kind, attach = core.TerminalConversation, t.core.Term.Attach
	}
	var reply *qroutonv1.AttachResponse
	err := attach(id, req.FromOffset, func(out core.Output) bool {
		event := terminalOutput(kind, id, out)
		event.GetTerminalOutput().Lifetime = h.lifetime(id)
		h.mu.Lock()
		defer h.mu.Unlock()
		if !h.deliverLocked(sub, event) {
			return false
		}
		c := h.controls[id]
		if c == nil {
			c = &control{}
			h.controls[id] = c
		}
		if !h.notifyLocked(sub, id, c) {
			return false
		}
		sub.attached[id] = true
		reply = &qroutonv1.AttachResponse{Lifetime: h.lifetime(id), Generation: c.generation(sub.client), Revision: c.revision}
		return true
	})
	if err != nil {
		return nil, err
	}
	if reply == nil {
		return nil, ErrNoSubscriber
	}
	return reply, nil
}

type target interface {
	GetTerminalId() string
	GetLifetime() string
}

type grant interface {
	target
	GetGeneration() uint64
}

func (h *Hub) input(ctx context.Context, req target, op func(*control, *subscriber) error) error {
	id := req.GetTerminalId()
	if req.GetLifetime() != h.lifetime(id) {
		return ErrLifetime
	}
	h.mu.Lock()
	sub, c := h.subs[clientID(ctx)], h.controls[id]
	h.mu.Unlock()
	if sub == nil {
		return ErrNoSubscriber
	}
	if c == nil {
		return ErrNoControl
	}
	c.input.Lock()
	defer c.input.Unlock()
	h.mu.Lock()
	defer h.mu.Unlock()
	if sub != h.subs[sub.client] {
		return ErrNoSubscriber
	}
	// A live stream may resume its retained grant before reattaching.
	if h.controls[id] != c || (!sub.attached[id] && c.owner != sub.client) {
		return ErrNoControl
	}
	if g, ok := req.(grant); ok && (c.owner != sub.client || c.revision != g.GetGeneration()) {
		return ErrNoControl
	}
	return op(c, sub)
}

// A PTY write or startup may block. Leave input locked, but let pumps and
// subscribers make progress.
func (h *Hub) unlocked(op func() error) error {
	h.mu.Unlock()
	defer h.mu.Lock()
	return op()
}

func validSize(size *qroutonv1.TerminalSize) bool {
	return size.GetCols() > 0 && size.GetRows() > 0 && size.GetCols() <= 65535 && size.GetRows() <= 65535
}

func (t *terminalService) AcquireControl(ctx context.Context, req *qroutonv1.AcquireControlRequest) (*qroutonv1.AcquireControlResponse, error) {
	if !validSize(req.GetSize()) {
		return nil, ErrNoSize
	}
	h, id := t.hub, req.GetTerminalId()
	reply := &qroutonv1.AcquireControlResponse{}
	err := h.input(ctx, req, func(c *control, sub *subscriber) error {
		if !sub.attached[id] {
			return ErrNoControl
		}
		if c.owner != "" && c.owner != sub.client && !req.GetTakeover() {
			return ErrTerminalBusy
		}
		err := h.unlocked(func() error {
			size := core.Size{Cols: int(req.GetSize().GetCols()), Rows: int(req.GetSize().GetRows())}
			if t.conversation(id) {
				return t.core.Term.Drive(id, size)
			}
			return t.core.Windows.Drive(id, size)
		})
		if err != nil {
			return err
		}
		if err := h.finishDriveLocked(id, c, sub.client); err != nil {
			return err
		}
		reply.Generation, reply.Revision = c.revision, c.revision
		return nil
	})
	return reply, err
}

// Drive already sized the PTY. A dropped stream keeps the new grant
// through grace, and an expired caller leaves the terminal unowned.
func (h *Hub) finishDriveLocked(id string, c *control, client string) error {
	if h.controls[id] != c {
		return ErrNoControl
	}
	if h.byID[client] == nil {
		h.transferLocked(id, c, "")
		return ErrNoSubscriber
	}
	h.transferLocked(id, c, client)
	return nil
}

func (t *terminalService) ReleaseControl(ctx context.Context, req *qroutonv1.ReleaseControlRequest) (*qroutonv1.ReleaseControlResponse, error) {
	return &qroutonv1.ReleaseControlResponse{}, t.hub.input(ctx, req, func(c *control, sub *subscriber) error {
		t.hub.transferLocked(req.GetTerminalId(), c, "")
		return nil
	})
}

func (t *terminalService) Detach(ctx context.Context, req *qroutonv1.DetachRequest) (*qroutonv1.DetachResponse, error) {
	return &qroutonv1.DetachResponse{}, t.hub.input(ctx, req, func(c *control, sub *subscriber) error {
		id := req.GetTerminalId()
		delete(sub.attached, id)
		if c.owner == sub.client {
			t.hub.transferLocked(id, c, "")
		}
		return nil
	})
}

func (t *terminalService) fixedLine(ctx context.Context, g grant) func(string, []byte) error {
	return func(id string, data []byte) error {
		if id != g.GetTerminalId() {
			return ErrNoControl
		}
		return t.write(ctx, g, data)
	}
}

func (t *terminalService) write(ctx context.Context, g grant, data []byte) error {
	id := g.GetTerminalId()
	return t.hub.input(ctx, g, func(*control, *subscriber) error {
		return t.hub.unlocked(func() error {
			if t.conversation(id) {
				return t.core.Term.Write(id, data)
			}
			return t.core.Windows.Write(id, data)
		})
	})
}

func (t *terminalService) Write(ctx context.Context, req *qroutonv1.WriteRequest) (*qroutonv1.WriteResponse, error) {
	return &qroutonv1.WriteResponse{}, t.write(ctx, req, req.GetData())
}

func (t *terminalService) Resize(ctx context.Context, req *qroutonv1.ResizeRequest) (*qroutonv1.ResizeResponse, error) {
	if !validSize(req.GetSize()) {
		return nil, ErrNoSize
	}
	id, cols, rows := req.GetTerminalId(), int(req.GetSize().GetCols()), int(req.GetSize().GetRows())
	return &qroutonv1.ResizeResponse{}, t.hub.input(ctx, req, func(*control, *subscriber) error {
		return t.hub.unlocked(func() error {
			if t.conversation(id) {
				return t.core.Term.Resize(id, cols, rows)
			}
			return t.core.Windows.Resize(id, cols, rows)
		})
	})
}

func (t *terminalService) Session(_ context.Context, req *qroutonv1.SessionRequest) (*qroutonv1.SessionResponse, error) {
	slug, conversation := t.core.TerminalSession(req.GetTerminalId())
	return &qroutonv1.SessionResponse{Slug: slug, ConversationId: conversation}, nil
}

func terminalOutput(kind core.TerminalKind, id string, out core.Output) *qroutonv1.Event {
	output := &qroutonv1.TerminalOutput{
		TerminalId: id,
		Kind:       terminalKind(kind),
		Data:       out.Data,
		Replay:     out.Replay,
		First:      out.First,
		Offset:     out.Offset,
		Reset_:     out.Reset,
	}
	if out.ExitCode != nil {
		code := int32(*out.ExitCode)
		output.ExitCode = &code
	}
	return &qroutonv1.Event{Payload: &qroutonv1.Event_TerminalOutput{TerminalOutput: output}}
}

func terminalKind(kind core.TerminalKind) qroutonv1.TerminalKind {
	switch kind {
	case core.TerminalConversation:
		return qroutonv1.TerminalKind_TERMINAL_KIND_CONVERSATION
	case core.TerminalTab:
		return qroutonv1.TerminalKind_TERMINAL_KIND_TAB
	}
	return qroutonv1.TerminalKind_TERMINAL_KIND_UNSPECIFIED
}
