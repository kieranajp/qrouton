package api

import (
	"context"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

const (
	// terminalAckBytes is a plain literal because the bridge copies it to the page.
	terminalAckBytes    = 65536
	terminalWindow      = 2 * terminalAckBytes
	terminalAskInterval = 5 * time.Second
	// terminalEvents bounds small writes, which fill a client's queue long
	// before their bytes fill the window.
	terminalEvents = 256
)

// feed is one terminal's output on its way to one client. The hub lock protects
// it, and next and behind change only under the terminal's output lock too.
type feed struct {
	sub  *subscriber
	kind core.TerminalKind
	id   string
	// acks is a client that says what it has drawn. Sending credits any other.
	acks bool
	// catchUp reads the terminal's ring under its output lock.
	catchUp catchUp
	next    uint64
	// inFlight is what the client has yet to draw, one span an event, oldest first.
	inFlight []span
	unacked  uint64
	// asked is where an unanswered early ask stands, or zero.
	asked uint64
	// behind says the ring holds output, and perhaps an exit, not yet sent.
	behind  bool
	filling bool
	ask     *time.Timer
}

type catchUp func(id string, fill core.Fill) error

type span struct{ from, to uint64 }

func (h *Hub) currentLocked(f *feed) bool {
	return h.subs[f.sub.client] == f.sub && f.sub.attached[f.id] == f
}

func (f *feed) sent(from uint64, size int) {
	if size == 0 {
		return
	}
	to := from + uint64(size)
	f.inFlight = append(f.inFlight, span{from, to})
	f.next = to
	f.unacked += uint64(size)
}

func (f *feed) drawn(offset uint64) {
	if offset >= f.asked {
		f.asked = 0
	}
	for len(f.inFlight) > 0 && f.inFlight[0].from < offset {
		first := &f.inFlight[0]
		upTo := min(offset, first.to)
		f.unacked -= upTo - first.from
		if first.from = upTo; upTo == first.to {
			f.inFlight = f.inFlight[1:]
		}
	}
}

// stop ends the asking. The feed must be on its way out, or caught up.
func (f *feed) stop() {
	if f.ask != nil {
		f.ask.Stop()
	}
}

// sendLocked sends live output or an exit, or leaves it in the ring.
func (h *Hub) sendLocked(f *feed, event *qroutonv1.Event) {
	if f.behind {
		return
	}
	out := event.GetTerminalOutput()
	if out != nil && (f.unacked >= terminalWindow || len(f.inFlight) >= terminalEvents) {
		f.behind = true
		if f.acks {
			f.ask = time.AfterFunc(terminalAskInterval, func() { h.askAgain(f) })
		}
		h.askEarlyLocked(f)
		return
	}
	if !h.enqueueLocked(f.sub, event) || out == nil {
		return
	}
	f.sent(out.GetOffset(), len(out.GetData()))
	h.askEarlyLocked(f)
}

// askEarlyLocked keeps an ask outstanding once half the event limit is undrawn,
// since small writes may never add up to the step a client acknowledges at.
func (h *Hub) askEarlyLocked(f *feed) {
	if f.acks && f.asked == 0 && len(f.inFlight) >= terminalEvents/2 && h.askLocked(f) {
		f.asked = f.next
	}
}

func (h *Hub) askLocked(f *feed) bool {
	return h.deliverLocked(f.sub, h.output(f.kind, f.id, core.Output{Offset: f.next}))
}

// askAgain has a silent client say where it is, which heals a lost ack.
func (h *Hub) askAgain(f *feed) {
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.currentLocked(f) && f.behind && h.askLocked(f) {
		f.ask.Reset(terminalAskInterval)
	}
}

func (h *Hub) output(kind core.TerminalKind, id string, out core.Output) *qroutonv1.Event {
	event := terminalOutput(kind, id, out)
	event.GetTerminalOutput().Lifetime = h.lifetime(id)
	return event
}

// ackLocked credits f up to offset and reports whether the caller must fill it.
func (f *feed) ackLocked(offset uint64) (fill bool, err error) {
	if offset > f.next {
		return false, ErrAckAhead
	}
	f.drawn(offset)
	if !f.behind || f.filling || f.unacked > terminalAckBytes {
		return false, nil
	}
	f.filling = true
	return true, nil
}

// credit counts output as drawn once it is sent to a client that never acks.
func (h *Hub) credit(sub *subscriber, out *qroutonv1.TerminalOutput) {
	h.mu.Lock()
	f := sub.attached[out.GetTerminalId()]
	fill := false
	if f != nil && !f.acks {
		fill, _ = f.ackLocked(out.GetOffset() + uint64(len(out.GetData())))
	}
	h.mu.Unlock()
	if fill {
		h.fill(f)
	}
}

func (t *terminalService) Ack(ctx context.Context, req *qroutonv1.AckRequest) (*qroutonv1.AckResponse, error) {
	h, id := t.hub, req.GetTerminalId()
	if req.GetLifetime() != h.lifetime(id) {
		return nil, ErrLifetime
	}
	f, fill, err := h.ack(clientID(ctx), id, req.GetOffset())
	if err != nil {
		return nil, err
	}
	if fill {
		h.fill(f)
	}
	return &qroutonv1.AckResponse{}, nil
}

func (h *Hub) ack(client, id string, offset uint64) (*feed, bool, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	sub := h.subs[client]
	if sub == nil {
		return nil, false, ErrNoSubscriber
	}
	f := sub.attached[id]
	if f == nil {
		return nil, false, nil
	}
	fill, err := f.ackLocked(offset)
	return f, fill, err
}

// fill sends a feed what it is owed while its client has room. The caller has
// set f.filling, and it is clear again by the time fill returns.
func (h *Hub) fill(f *feed) {
	for again := true; again; {
		err := f.catchUp(f.id, func(next func(uint64, int) (core.Output, bool)) { again = h.fillOnce(f, next) })
		if err != nil {
			h.mu.Lock()
			f.filling = false
			h.mu.Unlock()
			return
		}
	}
}

// fillOnce runs under the terminal's output lock, so output that follows the
// last retained byte goes to the client as live output, with no gap.
func (h *Hub) fillOnce(f *feed, next func(from uint64, limit int) (core.Output, bool)) (again bool) {
	h.mu.Lock()
	if !h.currentLocked(f) || !f.behind || f.unacked >= terminalWindow {
		f.filling = false
		h.mu.Unlock()
		return false
	}
	from, room := f.next, int(terminalWindow-f.unacked)
	h.mu.Unlock()

	out, more := next(from, room)
	code := out.ExitCode
	out.ExitCode = nil

	h.mu.Lock()
	defer h.mu.Unlock()
	if !h.currentLocked(f) || !h.deliverLocked(f.sub, h.output(f.kind, f.id, out)) {
		f.filling = false
		return false
	}
	f.sent(out.Offset, len(out.Data))
	if more {
		return true
	}
	f.behind, f.filling = false, false
	f.stop()
	if code != nil {
		h.deliverLocked(f.sub, h.exit(f.kind, f.id, *code))
	}
	return false
}
