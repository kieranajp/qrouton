package api

import (
	"context"
	"sync"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"google.golang.org/protobuf/proto"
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
	// size is what the terminal was last told to be, or nil before its first driver.
	size *qroutonv1.TerminalSize
}

func (h *Hub) lifetime(id string) string { return h.instance + "/" + id }

func (c *control) generation(client string) uint64 {
	if c.owner == client {
		return c.revision
	}
	return 0
}

func (h *Hub) notifyLocked(sub *subscriber, id string, c *control) bool {
	return h.tellLocked(sub, id, c, c.generation(sub.client), c.owner != "")
}

func (h *Hub) tellLocked(sub *subscriber, id string, c *control, generation uint64, controlled bool) bool {
	change := &qroutonv1.TerminalControl{TerminalId: id, Lifetime: h.lifetime(id), Generation: generation, Controlled: controlled, Revision: c.revision, Size: c.size}
	return h.deliverLocked(sub, &qroutonv1.Event{Payload: &qroutonv1.Event_TerminalControl{TerminalControl: change}})
}

// resizeLocked tells every attached window a new size before op applies it, so
// none draws the program's repaint at the old one. Only driver keeps a grant
// meanwhile.
func (h *Hub) resizeLocked(id string, c *control, driver string, size *qroutonv1.TerminalSize, op func() error) error {
	previous := c.size
	changed := !proto.Equal(previous, size)
	if changed {
		h.announceLocked(id, c, driver, size)
	}
	err := h.unlocked(op)
	if err != nil && changed && h.controls[id] == c {
		h.announceLocked(id, c, c.owner, previous)
	}
	return err
}

// announceLocked says controlled even of a terminal nobody holds. After a
// failed start, anything else would have every window retry it at once.
func (h *Hub) announceLocked(id string, c *control, driver string, size *qroutonv1.TerminalSize) {
	c.size = size
	for _, sub := range h.subs {
		if sub.attached[id] == nil {
			continue
		}
		generation := uint64(0)
		if sub.client == driver {
			generation = c.generation(driver)
		}
		h.tellLocked(sub, id, c, generation, true)
	}
}

func (h *Hub) transferLocked(id string, c *control, owner string) {
	if c.owner == owner {
		return
	}
	c.owner = owner
	c.revision++
	for _, sub := range h.subs {
		if sub.attached[id] != nil {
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
		// The size goes first, because the replay is laid out for it.
		if !h.notifyLocked(sub, id, c) || !h.replayLocked(f, out) {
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
	if !h.deliverLocked(f.sub, h.output(f.kind, f.id, out)) {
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
		return t.write(ctx, g, data, nil)
	}
}

// checkedLine types a line whose caller may leave, asking it once more when the
// line's turn comes.
func (t *terminalService) checkedLine(ctx context.Context, g grant) core.SendLine {
	return func(id string, data []byte, before func() error) error {
		if id != g.GetTerminalId() {
			return ErrNoControl
		}
		ctx, cancel := context.WithTimeout(context.WithoutCancel(ctx), core.LineTimeout)
		defer cancel()
		return t.write(ctx, g, data, before)
	}
}

// write returns when its caller goes, even if the PTY has yet to take the data.
func (t *terminalService) write(ctx context.Context, g grant, data []byte, before func() error) error {
	c, sub, err := t.hub.controlFor(ctx, g)
	if err != nil {
		return err
	}
	done := make(chan error, 1)
	t.writes.Go(func() { done <- t.writeAs(ctx, c, sub, g, data, before) })
	select {
	case err := <-done:
		return err
	case <-ctx.Done():
		return ctx.Err()
	}
}

// writeAs checks the grant once its turn comes, so input queued behind a
// blocked write is refused if another client took over meanwhile.
func (t *terminalService) writeAs(ctx context.Context, c *control, sub *subscriber, g grant, data []byte, before func() error) error {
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
	if before != nil {
		if err := before(); err != nil {
			return err
		}
	}
	id := g.GetTerminalId()
	if t.conversation(id) {
		return t.core.Term.Write(id, data)
	}
	return t.core.Windows.Write(id, data)
}

func (t *terminalService) Write(ctx context.Context, req *qroutonv1.WriteRequest) (*qroutonv1.WriteResponse, error) {
	return &qroutonv1.WriteResponse{}, t.write(ctx, req, req.GetData(), nil)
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
	if out.Reset || out.Modes != "" {
		output.Modes = &out.Modes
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
