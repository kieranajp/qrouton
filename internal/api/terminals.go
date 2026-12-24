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
	// writes counts the PTY writes under way, which end with their PTY.
	writes sync.WaitGroup
}

func (t *terminalService) conversation(id string) bool {
	_, ok := t.core.Sessions.ByTerminal(id)
	return ok
}

// Each control lasts as long as one terminal. The hub lock protects its
// fields. changes serialises who drives and at what size. writes orders input,
// and a full PTY can hold it forever, so nothing that takes changes waits for it.
type control struct {
	changes  sync.Mutex
	writes   sync.Mutex
	owner    string
	revision uint64
	sizes    sizeHistory
}

func (h *Hub) lifetime(id string) string { return h.instance + "/" + id }

func (c *control) generation(client string) uint64 {
	if c.owner == client {
		return c.revision
	}
	return 0
}

// notifyLocked tells a stream who drives now, beside the size its own place in
// the output is drawn at.
func (h *Hub) notifyLocked(f *feed, c *control) bool {
	return h.tellLocked(f, c, c.generation(f.sub.client), c.owner != "")
}

func (h *Hub) tellLocked(f *feed, c *control, generation uint64, controlled bool) bool {
	change := &qroutonv1.TerminalControl{TerminalId: f.id, Lifetime: h.lifetime(f.id), Generation: generation, Controlled: controlled,
		Revision: c.revision, Size: f.size.size, SizeRevision: f.size.revision}
	return h.deliverLocked(f.sub, &qroutonv1.Event{Payload: &qroutonv1.Event_TerminalControl{TerminalControl: change}})
}

// resizeLocked announces a new size before op applies it, so no window draws
// the program's repaint at the old one. Only driver keeps a grant meanwhile. A
// takeover at the same size counts, since it marks where the new grant begins.
func (h *Hub) resizeLocked(id string, c *control, driver string, size *qroutonv1.TerminalSize, op func() error) error {
	previous, next := c.sizes.latest(), sizeMark{size: size, revision: c.revision}
	if c.owner != driver {
		next.revision++
	}
	changed := !previous.same(next)
	if changed {
		c.sizes.set(next)
		h.announceLocked(id, c, driver)
	}
	err := h.unlocked(op)
	if err != nil && changed && h.controls[id] == c {
		c.sizes.undo(previous)
		h.announceLocked(id, c, c.owner)
	}
	return err
}

// announceLocked says controlled even of a terminal nobody holds. After a
// failed start, anything else would have every window retry it at once.
func (h *Hub) announceLocked(id string, c *control, driver string) {
	size := c.sizes.latest()
	for _, sub := range h.subs {
		f := sub.attached[id]
		if f == nil || !h.roomLocked(f) {
			continue
		}
		generation := uint64(0)
		if sub.client == driver {
			generation = c.generation(driver)
		}
		f.size = size
		if h.tellLocked(f, c, generation, true) {
			f.told()
			h.askEarlyLocked(f)
		}
	}
}

func (h *Hub) transferLocked(id string, c *control, owner string) {
	if c.owner == owner {
		return
	}
	c.owner = owner
	c.revision++
	for _, sub := range h.subs {
		if f := sub.attached[id]; f != nil {
			h.notifyLocked(f, c)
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
	f := &feed{sub: sub, kind: core.TerminalTab, id: id, acks: req.GetAcks(), catchUp: t.core.Windows.CatchUp}
	attach := t.core.Windows.Attach
	if t.conversation(id) {
		f.kind, f.catchUp = core.TerminalConversation, t.core.Term.CatchUp
		attach = t.core.Term.Attach
	}
	var reply *qroutonv1.AttachResponse
	err := attach(id, req.FromOffset, func(out core.Output) bool {
		h.mu.Lock()
		defer h.mu.Unlock()
		c := h.controls[id]
		if c == nil {
			c = &control{}
			h.controls[id] = c
		}
		if !h.replayLocked(f, out) || !h.notifyLocked(f, c) {
			return false
		}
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

// replayLocked attaches a fresh feed, because the client draws a replay from scratch.
func (h *Hub) replayLocked(f *feed, out core.Output) bool {
	to := out.Offset + uint64(len(out.Data))
	if c := h.controls[f.id]; c != nil {
		c.sizes.wrote(to)
	}
	if !h.sendSizedLocked(f, out, to+1) {
		return false
	}
	f.sub.forget(f.id)
	f.next = out.Offset
	f.sent(out.Offset, len(out.Data))
	f.sub.attached[f.id] = f
	return true
}

// serve replays a tab to its first driver, if that client still watches it.
func (h *Hub) serve(sub *subscriber, id string, out core.Output) bool {
	h.mu.Lock()
	defer h.mu.Unlock()
	f := sub.attached[id]
	return f != nil && h.replayLocked(&feed{sub: sub, kind: f.kind, id: id, acks: f.acks, catchUp: f.catchUp}, out)
}

type target interface {
	GetTerminalId() string
	GetLifetime() string
}

type grant interface {
	target
	GetGeneration() uint64
}

func (h *Hub) controlFor(ctx context.Context, req target) (*control, *subscriber, error) {
	id := req.GetTerminalId()
	if req.GetLifetime() != h.lifetime(id) {
		return nil, nil, ErrLifetime
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	sub, c := h.subs[clientID(ctx)], h.controls[id]
	if sub == nil {
		return nil, nil, ErrNoSubscriber
	}
	if c == nil {
		return nil, nil, ErrNoControl
	}
	return c, sub, h.allowLocked(c, sub, req)
}

// change runs op with h.mu held and req's claim on the terminal checked.
func (h *Hub) change(ctx context.Context, req target, op func(*control, *subscriber) error) error {
	c, sub, err := h.controlFor(ctx, req)
	if err != nil {
		return err
	}
	c.changes.Lock()
	defer c.changes.Unlock()
	h.mu.Lock()
	defer h.mu.Unlock()
	if err := h.allowLocked(c, sub, req); err != nil {
		return err
	}
	return op(c, sub)
}

func (h *Hub) allowLocked(c *control, sub *subscriber, req target) error {
	id := req.GetTerminalId()
	if sub != h.subs[sub.client] {
		return ErrNoSubscriber
	}
	// A live stream may resume its retained grant before reattaching.
	if h.controls[id] != c || (sub.attached[id] == nil && c.owner != sub.client) {
		return ErrNoControl
	}
	if g, ok := req.(grant); ok && (c.owner != sub.client || c.revision != g.GetGeneration()) {
		return ErrNoControl
	}
	return nil
}

// Starting or sizing a PTY takes time. Let pumps and subscribers make progress.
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
	err := h.change(ctx, req, func(c *control, sub *subscriber) error {
		if sub.attached[id] == nil {
			return ErrNoControl
		}
		if c.owner != "" && c.owner != sub.client && !req.GetTakeover() {
			return ErrTerminalBusy
		}
		err := h.resizeLocked(id, c, sub.client, req.GetSize(), func() error {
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
		if t.conversation(id) {
			return nil
		}
		return h.unlocked(func() error {
			return t.core.Windows.ServeDriver(id, func(out core.Output) bool { return h.serve(sub, id, out) })
		})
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
	// The old driver can expire while the PTY is sized, which uses up the
	// revision this size was announced under.
	if size := c.sizes.latest(); size.size != nil && size.revision != c.revision {
		size.revision = c.revision
		c.sizes.set(size)
		h.announceLocked(id, c, client)
	}
	return nil
}

func (t *terminalService) ReleaseControl(ctx context.Context, req *qroutonv1.ReleaseControlRequest) (*qroutonv1.ReleaseControlResponse, error) {
	return &qroutonv1.ReleaseControlResponse{}, t.hub.change(ctx, req, func(c *control, sub *subscriber) error {
		t.hub.transferLocked(req.GetTerminalId(), c, "")
		return nil
	})
}

func (t *terminalService) Detach(ctx context.Context, req *qroutonv1.DetachRequest) (*qroutonv1.DetachResponse, error) {
	return &qroutonv1.DetachResponse{}, t.hub.change(ctx, req, func(c *control, sub *subscriber) error {
		id := req.GetTerminalId()
		sub.forget(id)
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

// write returns when its caller goes, even if the PTY has yet to take the data.
func (t *terminalService) write(ctx context.Context, g grant, data []byte) error {
	c, sub, err := t.hub.controlFor(ctx, g)
	if err != nil {
		return err
	}
	done := make(chan error, 1)
	t.writes.Go(func() { done <- t.writeAs(ctx, c, sub, g, data) })
	select {
	case err := <-done:
		return err
	case <-ctx.Done():
		return ctx.Err()
	}
}

// writeAs checks the grant once its turn comes, so input queued behind a
// blocked write is refused if another client took over meanwhile.
func (t *terminalService) writeAs(ctx context.Context, c *control, sub *subscriber, g grant, data []byte) error {
	c.writes.Lock()
	defer c.writes.Unlock()
	if err := ctx.Err(); err != nil {
		return err
	}
	t.hub.mu.Lock()
	err := t.hub.allowLocked(c, sub, g)
	t.hub.mu.Unlock()
	if err != nil {
		return err
	}
	id := g.GetTerminalId()
	if t.conversation(id) {
		return t.core.Term.Write(id, data)
	}
	return t.core.Windows.Write(id, data)
}

func (t *terminalService) Write(ctx context.Context, req *qroutonv1.WriteRequest) (*qroutonv1.WriteResponse, error) {
	return &qroutonv1.WriteResponse{}, t.write(ctx, req, req.GetData())
}

func (t *terminalService) Resize(ctx context.Context, req *qroutonv1.ResizeRequest) (*qroutonv1.ResizeResponse, error) {
	if !validSize(req.GetSize()) {
		return nil, ErrNoSize
	}
	id, cols, rows := req.GetTerminalId(), int(req.GetSize().GetCols()), int(req.GetSize().GetRows())
	return &qroutonv1.ResizeResponse{}, t.hub.change(ctx, req, func(c *control, sub *subscriber) error {
		return t.hub.resizeLocked(id, c, sub.client, req.GetSize(), func() error {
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
