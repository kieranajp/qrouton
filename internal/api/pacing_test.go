package api

import (
	"bytes"
	"context"
	"errors"
	"math/rand/v2"
	"sync"
	"testing"
	"testing/synctest"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

// reel is a terminal without a process: a ring, and the lock that orders what
// it emits.
type reel struct {
	h    *Hub
	mu   sync.Mutex
	ring *core.Ring
	all  []byte
	exit *int
	// grids is each size the terminal took, and where in all it did.
	grids  []grid
	gridMu sync.Mutex
}

type grid struct {
	at   uint64
	cols int32
}

const reelID = "window-1"

var errDriveFailed = errors.New("the PTY would not take that size")

func newReel(h *Hub) *reel { return &reel{h: h, ring: core.NewRing(core.WindowScrollback)} }

func (r *reel) write(data []byte) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.all = append(r.all, data...)
	r.h.TerminalOutput(core.TerminalTab, reelID, core.Output{Data: data, Offset: r.ring.Write(data)})
}

// flood writes size bytes as the pump would, in reads of at most 4 KiB.
func (r *reel) flood(size int) {
	for ; size > 0; size -= 4096 {
		r.write(bytes.Repeat([]byte{byte(size >> 12)}, min(size, 4096)))
	}
}

// resize sizes the terminal as its driver, or fails to. Like a real one it does
// not hold the output lock.
func (r *reel) resize(cols int32, failure error) {
	h := r.h
	if failure == nil {
		r.gridMu.Lock()
		r.grids = append(r.grids, grid{uint64(len(r.all)), cols})
		r.gridMu.Unlock()
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	c := h.controls[reelID]
	if c == nil {
		c = &control{owner: "driver", revision: 1}
		c.sizes.wrote(uint64(len(r.all)))
		h.controls[reelID] = c
	}
	_ = h.resizeLocked(reelID, c, "driver", &qroutonv1.TerminalSize{Cols: cols, Rows: 24}, func() error { return failure })
}

// checkGrid fails if any of the output from one offset to another was written at
// a size other than cols.
func (r *reel) checkGrid(t *testing.T, from, to uint64, cols int32) {
	t.Helper()
	r.gridMu.Lock()
	defer r.gridMu.Unlock()
	var start int32
	for _, g := range r.grids {
		if g.at <= from {
			start = g.cols
		} else if g.at < to && g.cols != cols {
			t.Fatalf("output from %d to %d was drawn at %d columns, though the terminal took %d at %d", from, to, cols, g.cols, g.at)
		}
	}
	if from < to && start != 0 && start != cols {
		t.Fatalf("output from %d to %d was drawn at %d columns, want %d", from, to, cols, start)
	}
}

func (r *reel) finish(code int) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.exit = &code
	r.h.TerminalExit(core.TerminalTab, reelID, code)
}

func (r *reel) catchUp(_ string, fill core.Fill) error {
	r.mu.Lock()
	defer r.mu.Unlock()
	fill(func(from uint64, limit int) (core.Output, bool) {
		data, start, more := r.ring.Next(from, limit)
		return core.Output{Data: data, Offset: start, Reset: start != from, ExitCode: r.exit}, more
	})
	return nil
}

func (r *reel) attach(sub *subscriber, acks bool) {
	r.mu.Lock()
	defer r.mu.Unlock()
	data, start, _ := r.ring.Since(0)
	r.h.mu.Lock()
	defer r.h.mu.Unlock()
	f := &feed{sub: sub, kind: core.TerminalTab, id: reelID, acks: acks, catchUp: r.catchUp}
	r.h.replayLocked(f, core.Output{Data: data, Offset: start, Replay: true, ExitCode: r.exit})
}

// drawing is a client's copy of the terminal, checked against what was written.
type drawing struct {
	t     *testing.T
	sub   *subscriber
	next  uint64
	bytes int
	jumps int
	asked int
	exit  *int32
	// cols is the size drawn at now, or zero before one is known.
	cols int32
}

func (d *drawing) drain(r *reel) *drawing {
	d.t.Helper()
	for len(d.sub.queue) > 0 {
		d.step(r)
	}
	return d
}

// step draws one event. A chunk must follow the last or say it jumped.
func (d *drawing) step(r *reel) {
	d.t.Helper()
	r.mu.Lock()
	defer r.mu.Unlock()
	event := <-d.sub.queue
	if exit := event.GetTerminalExit(); exit != nil {
		if d.exit != nil || d.next != uint64(len(r.all)) {
			d.t.Fatalf("exit after %d of %d bytes", d.next, len(r.all))
		}
		d.exit = &exit.Code
	}
	if size := event.GetTerminalControl().GetSize(); size != nil {
		d.cols = size.GetCols()
	}
	out := event.GetTerminalOutput()
	if out == nil {
		return
	}
	at, end := out.GetOffset(), out.GetOffset()+uint64(len(out.GetData()))
	for _, change := range out.GetSizes() {
		if to := max(at, change.GetOffset()); to > end {
			d.t.Fatalf("output ending at %d carries a size for %d", end, to)
		} else {
			r.checkGrid(d.t, at, to, d.cols)
			at = to
		}
		d.cols = change.GetSize().GetCols()
	}
	r.checkGrid(d.t, at, end, d.cols)
	if len(out.GetData()) == 0 && !out.GetReplay() {
		d.asked++
	}
	if !out.GetReplay() && out.GetOffset() != d.next {
		if !out.GetReset_() || out.GetOffset() < d.next {
			d.t.Fatalf("output went from %d to %d, reset %v", d.next, out.GetOffset(), out.GetReset_())
		}
		d.jumps++
	} else if !out.GetReplay() && out.GetReset_() {
		d.t.Fatalf("contiguous output at %d was marked a jump", d.next)
	}
	d.next = out.GetOffset() + uint64(len(out.GetData()))
	if !bytes.Equal(out.GetData(), r.all[out.GetOffset():d.next]) {
		d.t.Fatalf("output at %d is not what was written there", out.GetOffset())
	}
	d.bytes += len(out.GetData())
}

func paced(t *testing.T) (*Hub, *reel, *drawing) {
	t.Helper()
	h := NewHub()
	_, sub := observer(t, h)
	r := newReel(h)
	r.attach(sub, true)
	return h, r, &drawing{t: t, sub: sub}
}

// ackTo is the Ack call without the RPC.
func ackTo(t *testing.T, h *Hub, client string, offset uint64) {
	t.Helper()
	f, fill, err := h.ack(client, reelID, offset)
	if err != nil {
		t.Fatal(err)
	}
	if fill {
		h.fill(f)
	}
}

// Catches output sent past the window, a resume before half of it is drawn, and
// a gap or repeat where held output meets live output.
func TestPacingHoldsOutputPastTheWindowAndResumesWithoutAGap(t *testing.T) {
	h, r, d := paced(t)
	r.flood(200 << 10)
	if d.drain(r); d.bytes != terminalWindow {
		t.Fatalf("sent %d bytes unacknowledged, want %d", d.bytes, terminalWindow)
	}
	ackTo(t, h, d.sub.client, terminalAckBytes-1)
	if d.drain(r); d.bytes != terminalWindow {
		t.Fatal("resumed with more than half the window undrawn")
	}
	ackTo(t, h, d.sub.client, terminalAckBytes)
	d.drain(r)
	ackTo(t, h, d.sub.client, d.next)
	r.write([]byte("live"))
	if d.drain(r); d.bytes != 200<<10+4 || d.jumps != 0 {
		t.Fatalf("drew %d bytes with %d jumps", d.bytes, d.jumps)
	}
}

// Catches a client that falls behind the ring getting stale bytes, a jump it is
// not told of, more than the window at once, or a tail that is not the last.
func TestPacingJumpsToWhatTheRingHoldsAndEndsOnTheLastByteThenTheExit(t *testing.T) {
	h, r, d := paced(t)
	r.flood(2 << 20)
	r.write([]byte("last"))
	r.finish(7)
	if d.drain(r); d.exit != nil {
		t.Fatal("the exit overtook output still held back")
	}
	for d.exit == nil {
		before := d.bytes
		ackTo(t, h, d.sub.client, d.next)
		if d.drain(r); d.bytes == before || d.bytes-before > terminalWindow {
			t.Fatalf("one acknowledgement released %d bytes", d.bytes-before)
		}
	}
	if d.jumps != 1 || *d.exit != 7 || d.next != uint64(len(r.all)) || d.bytes != terminalWindow+core.WindowScrollback {
		t.Fatalf("drew %d bytes to %d of %d with %d jumps, exit %d", d.bytes, d.next, len(r.all), d.jumps, *d.exit)
	}
}

// Catches credit counted by offset rather than by bytes sent: a jump moves the
// offset without sending, and a late or repeated ack must free nothing.
func TestPacingCreditsOnlyBytesInFlight(t *testing.T) {
	type step struct{ offset, unacked uint64 }
	for _, steps := range [][]step{
		{{30, 320}, {30, 320}, {10, 320}, {150, 200}, {900, 200}, {1000, 200}, {1050, 150}, {1200, 0}, {0, 0}},
		{{1050, 150}, {1200, 0}},
	} {
		f := &feed{}
		f.sent(0, 100)
		f.sent(100, 50)
		f.sent(1000, 200)
		for _, step := range steps {
			if f.drawn(step.offset); f.unacked != step.unacked {
				t.Fatalf("drawn to %d leaves %d in flight, want %d", step.offset, f.unacked, step.unacked)
			}
		}
		if len(f.inFlight) != 0 {
			t.Fatalf("kept %v", f.inFlight)
		}
	}
}

// Catches a terminal that stays frozen because its client's ack was lost, asks
// sent once it has caught up, and asks for a feed that has gone.
func TestPacingAsksASilentClientAgain(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		h, r, d := paced(t)
		r.flood(140 << 10)
		d.drain(r)
		time.Sleep(3*terminalAskInterval + time.Second)
		synctest.Wait()
		if d.drain(r); d.asked != 3 {
			t.Fatalf("asked %d times in sixteen seconds, want 3", d.asked)
		}
		ackTo(t, h, d.sub.client, d.next)
		time.Sleep(3 * terminalAskInterval)
		synctest.Wait()
		if d.drain(r); d.asked != 3 || d.next != uint64(len(r.all)) {
			t.Fatalf("asked %d times, drew %d of %d", d.asked, d.next, len(r.all))
		}
		ackTo(t, h, d.sub.client, d.next)
		r.flood(140 << 10)
		d.drain(r)
		ackTo(t, h, d.sub.client, d.next)
		r.flood(140 << 10)
		time.Sleep(terminalAskInterval + time.Second)
		synctest.Wait()
		if d.drain(r); d.asked != 4 {
			t.Fatalf("two spells behind asked %d times, want 1", d.asked-3)
		}
	})
}

// Catches an ask that outlives the feed it is for.
func TestPacingStopsAskingOnceAFeedHasGone(t *testing.T) {
	for name, leave := range map[string]func(*Hub, *subscriber){
		"detach": func(h *Hub, sub *subscriber) { h.mu.Lock(); sub.forget(reelID); h.mu.Unlock() },
		"retire": func(h *Hub, _ *subscriber) { h.TerminalRetired(reelID) },
		"stream": func(h *Hub, sub *subscriber) { h.unsubscribe(sub) },
	} {
		h, r, d := paced(t)
		r.flood(400 << 10)
		f := d.sub.attached[reelID]
		if f.ask == nil || !f.behind {
			t.Fatal("the flood left nothing to ask about")
		}
		leave(h, d.sub)
		if f.ask.Stop() {
			t.Fatalf("%s left the ask running", name)
		}
	}
}

// Catches a flood of tiny writes ending the client's whole stream: its queue
// fills with events while their bytes are still far below the window.
func TestPacingBoundsEventsAsWellAsBytes(t *testing.T) {
	for _, acks := range []bool{true, false} {
		h, r, d := paced(t)
		r.attach(d.sub, acks)
		d.drain(r)
		for range 3 * queueSize {
			r.write([]byte("12345678"))
		}
		if h.streamFor(d.sub.client) != d.sub || len(d.sub.queue) > terminalEvents+1 {
			t.Fatalf("acks %v: %d events queued, stream ended by %v", acks, len(d.sub.queue), d.sub.reason)
		}
		if d.drain(r); acks {
			if d.asked != 1 {
				t.Fatalf("asked %d times on the way to the limit, want once", d.asked)
			}
			ackTo(t, h, d.sub.client, d.next)
		} else {
			h.credit(d.sub, h.output(core.TerminalTab, reelID, core.Output{Offset: d.next}).GetTerminalOutput())
		}
		if d.drain(r); d.next != uint64(len(r.all)) || d.jumps != 0 {
			t.Fatalf("acks %v: drew %d of %d bytes, %d jumps", acks, d.next, len(r.all), d.jumps)
		}
	}
}

// Catches an ask swallowed by the output around it, which would lose the answer.
func TestPacingNeverMergesAnAsk(t *testing.T) {
	h := NewHub()
	at := func(offset uint64, data string) *qroutonv1.Event {
		return h.output(core.TerminalTab, reelID, core.Output{Data: []byte(data), Offset: offset})
	}
	for _, pair := range [][2]*qroutonv1.Event{{at(0, "a"), at(1, "")}, {at(1, ""), at(1, "b")}} {
		queue := make(chan *qroutonv1.Event, 1)
		queue <- pair[1]
		if event, held := coalesce(pair[0], queue); event != pair[0] || (held == nil && len(queue) == 0) {
			t.Fatalf("merged an ask into %v", event)
		}
	}
}

// Catches a client that cannot ack stalling for ever, and one paced by nothing.
func TestPacingCreditsAClientThatNeverAcksAsItIsSent(t *testing.T) {
	h, r, d := paced(t)
	r.attach(d.sub, false)
	<-d.sub.queue
	r.flood(1 << 20)
	r.finish(0)
	var got []byte
	for sent := 0; len(d.sub.queue) > 0; sent++ {
		event := <-d.sub.queue
		if queued := len(d.sub.queue) * 4096; queued > terminalWindow+4096 {
			t.Fatalf("%d bytes queued", queued)
		}
		if out := event.GetTerminalOutput(); out != nil {
			got = append(got, out.GetData()...)
			h.credit(d.sub, out)
		} else if event.GetTerminalExit() != nil {
			d.exit = new(int32)
		}
	}
	if d.exit == nil || !bytes.HasSuffix(got, r.all[len(r.all)-core.WindowScrollback:]) {
		t.Fatalf("got %d bytes, exit %v", len(got), d.exit)
	}
}

// Catches a reload whose new page inherits the old one's debt, a late ack that
// frees more than the new feed has in flight, and a takeover that resets either.
func TestPacingStartsAfreshOnEachAttachAndSurvivesATakeover(t *testing.T) {
	h, r, d := paced(t)
	r.flood(1 << 20)
	d.drain(r)
	late := d.next
	old := d.sub.attached[reelID]
	r.attach(d.sub, true)
	f := d.sub.attached[reelID]
	if f == old || old.ask.Stop() || f.behind || f.unacked != core.WindowScrollback {
		t.Fatalf("the new page starts with %d in flight, behind %v", f.unacked, f.behind)
	}
	ackTo(t, h, d.sub.client, late)
	if f.unacked != core.WindowScrollback {
		t.Fatal("an ack from before the replay freed part of it")
	}
	r.write([]byte("held"))
	c := &control{}
	h.mu.Lock()
	h.controls[reelID] = c
	h.transferLocked(reelID, c, "another")
	h.mu.Unlock()
	if d.sub.attached[reelID] != f || !f.behind {
		t.Fatal("a takeover replaced the feed")
	}
	d.drain(r)
	ackTo(t, h, d.sub.client, d.next)
	if d.drain(r); d.next != uint64(len(r.all)) || d.jumps != 0 {
		t.Fatalf("drew to %d of %d, %d jumps", d.next, len(r.all), d.jumps)
	}
}

// Catches a fill that carries on into a feed that a detach or reload replaced.
func TestPacingStopsFillingAFeedThatHasBeenReplaced(t *testing.T) {
	for _, during := range []bool{false, true} {
		h, r, d := paced(t)
		r.flood(1 << 20)
		d.drain(r)
		f := d.sub.attached[reelID]
		replace := func() {
			h.mu.Lock()
			defer h.mu.Unlock()
			d.sub.forget(reelID)
		}
		if !during {
			replace()
		}
		f.catchUp = func(id string, fill core.Fill) error {
			return r.catchUp(id, func(next func(uint64, int) (core.Output, bool)) {
				fill(func(from uint64, limit int) (core.Output, bool) {
					replace()
					return next(from, limit)
				})
			})
		}
		f.drawn(f.next)
		f.filling = true
		h.fill(f)
		if len(d.sub.queue) != 0 || f.filling {
			t.Fatalf("a replaced feed was sent %d more events, filling %v", len(d.sub.queue), f.filling)
		}
	}
}

// Catches an ack that credits output never sent, or that fails for a terminal
// the client has already left.
func TestPacingAnswersAcksThatNameNothingCurrent(t *testing.T) {
	s, _, tab := serveTerminals(t, "/bin/cat")
	ctx, sub := observer(t, s.hub)
	ack := func(lifetime string, offset uint64) error {
		_, err := s.Ack(ctx, &qroutonv1.AckRequest{TerminalId: tab, Lifetime: lifetime, Offset: offset})
		return err
	}
	life := s.hub.lifetime(tab)
	if err := ack(life, 9); err != nil {
		t.Fatalf("ack of a terminal never attached = %v", err)
	}
	if _, err := s.Attach(ctx, &qroutonv1.AttachRequest{TerminalId: tab, Acks: true}); err != nil {
		t.Fatal(err)
	}
	if err := ack(life, 1); err != ErrAckAhead {
		t.Fatalf("ack past what was sent = %v", err)
	}
	if err := ack("previous", 0); err != ErrLifetime {
		t.Fatalf("ack from another daemon's page = %v", err)
	}
	if _, err := s.Detach(ctx, &qroutonv1.DetachRequest{TerminalId: tab, Lifetime: life}); err != nil {
		t.Fatal(err)
	}
	if err := ack(life, 9); err != nil {
		t.Fatalf("late ack after a detach = %v", err)
	}
	s.hub.unsubscribe(sub)
	if err := ack(life, 0); err != ErrNoSubscriber {
		t.Fatalf("ack with no stream = %v", err)
	}
}

// Catches a feed held at the event limit with no ask outstanding: here the ask
// is answered, and output caught up behind it reaches the limit again.
func TestPacingAsksAgainWhenCatchingUpReachesTheEventLimit(t *testing.T) {
	h, r, d := paced(t)
	draw := func(events int) {
		for asked := d.asked; events > 0; events-- {
			if d.step(r); d.asked > asked {
				asked = d.asked
				ackTo(t, h, d.sub.client, d.next)
			}
		}
	}
	draw(1)
	for range terminalEvents/2 - 1 {
		r.write(make([]byte, 517))
	}
	r.write([]byte("x"))
	draw(terminalEvents/2 - 1)
	ackTo(t, h, d.sub.client, d.next)
	for range terminalEvents {
		r.write([]byte("x"))
	}
	draw(2)
	r.write([]byte("x"))
	r.write([]byte("x"))
	for len(d.sub.queue) > 0 {
		draw(1)
	}
	if f := d.sub.attached[reelID]; f.behind || d.next != uint64(len(r.all)) {
		t.Fatalf("drew %d of %d with %d events in flight, behind %v", d.next, len(r.all), len(f.inFlight), f.behind)
	}
}

// Catches a stall only the five-second ask would end, for writes of any size
// and a page that draws at any moment. No time passes, so no such ask comes.
func TestPacingNeverNeedsTheFiveSecondAsk(t *testing.T) {
	for _, largest := range []int{16, 600, 1200, 32 << 10} {
		for seed := range uint64(40) {
			h, r, d := paced(t)
			source := rand.New(rand.NewPCG(seed, uint64(largest)))
			var acked uint64
			asked := 0
			// Drawing one event at a time lets acks land part-way through a queue.
			draw := func() {
				for keep := source.IntN(len(d.sub.queue) + 1); len(d.sub.queue) > keep; {
					d.step(r)
					if d.asked > asked || d.next-acked >= terminalAckBytes {
						asked, acked = d.asked, d.next
						ackTo(t, h, d.sub.client, acked)
					}
				}
			}
			for i := 0; i < 4000 && len(r.all) < 2<<20; i++ {
				r.write(bytes.Repeat([]byte{byte(i)}, 1+source.IntN([]int{largest, 1}[i>>9&1])))
				if source.IntN(200) == 0 {
					draw()
				}
			}
			r.finish(3)
			for idle := 0; d.exit == nil && idle < 50; idle++ {
				if draw(); len(d.sub.queue) > 0 {
					idle = 0
				}
			}
			if d.exit == nil {
				t.Fatalf("writes up to %d, seed %d: stalled at %d of %d with %d events undrawn", largest, seed, d.next, len(r.all), len(d.sub.attached[reelID].inFlight))
			}
		}
	}
}

// Catches a stall, gap, repeat or early exit in any interleaving of a writer and
// a client whose acks run concurrently with it.
func TestPacingDeliversEveryByteOrSaysItJumped(t *testing.T) {
	for seed := range uint64(20) {
		h, r, d := paced(t)
		source := rand.New(rand.NewPCG(seed, 1))
		sizes := make([]int, 300)
		for i := range sizes {
			sizes[i] = 1 + source.IntN(32<<10)
		}
		go func() {
			for i, size := range sizes {
				if i%7 == 0 {
					r.resize(int32(80+i), nil)
				}
				r.write(bytes.Repeat([]byte{byte(i)}, size))
			}
			r.finish(3)
		}()
		ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
		var acked uint64
		for d.exit == nil {
			d.drain(r)
			if d.next-acked >= terminalAckBytes {
				acked = d.next
				ackTo(t, h, d.sub.client, acked)
			}
			if ctx.Err() != nil {
				t.Fatalf("seed %d stalled at %d", seed, d.next)
			}
		}
		cancel()
	}
}

// Catches a size sent ahead of the output a slow viewer has yet to draw, or
// merged into the output on both sides of it.
func TestASizeReachesASlowViewerWhereItTookEffect(t *testing.T) {
	_, r, d := paced(t)
	r.resize(120, nil)
	r.flood(terminalWindow)
	d.drain(r)
	r.write([]byte("at 120"))
	for i := range int32(3) {
		r.resize(100+i, nil)
		r.resize(80+i, nil)
		r.write([]byte("at 80 and up"))
	}
	r.resize(70, errDriveFailed)
	r.write([]byte("still at 82"))
	h := r.h
	h.mu.Lock()
	_ = h.resizeLocked(reelID, h.controls[reelID], "driver", &qroutonv1.TerminalSize{Cols: 70, Rows: 24}, func() error {
		r.write([]byte("also at 82"))
		return errDriveFailed
	})
	h.mu.Unlock()
	r.resize(60, nil)
	if len(d.sub.queue) != 0 {
		t.Fatalf("a viewer with output held was sent %d events", len(d.sub.queue))
	}
	ackTo(t, r.h, d.sub.client, d.next)
	d.drain(r)
	if d.next != uint64(len(r.all)) || d.cols != 60 || d.jumps != 0 {
		t.Fatalf("drew to %d of %d at %d columns, %d jumps", d.next, len(r.all), d.cols, d.jumps)
	}
	r.write([]byte("live again"))
	if d.drain(r); d.next != uint64(len(r.all)) {
		t.Fatalf("live output stopped at %d of %d", d.next, len(r.all))
	}
}

// Catches a viewer whose backlog was dropped, or one attaching, drawing what is
// left at the newest size.
func TestAReplayAndAJumpStartAtTheSizeTheirFirstByteWasDrawnFor(t *testing.T) {
	h, r, d := paced(t)
	r.resize(120, nil)
	r.flood(terminalWindow)
	d.drain(r)
	r.resize(110, nil)
	r.flood(core.WindowScrollback)
	r.resize(90, nil)
	r.flood(core.WindowScrollback / 2)
	r.resize(70, nil)
	r.flood(4096)
	ackTo(t, h, d.sub.client, d.next)
	d.drain(r)
	for d.next < uint64(len(r.all)) {
		ackTo(t, h, d.sub.client, d.next)
		d.drain(r)
	}
	if d.jumps != 1 || d.cols != 70 {
		t.Fatalf("a viewer left behind made %d jumps and ended at %d columns", d.jumps, d.cols)
	}
	_, sub := observer(t, h)
	r.attach(sub, true)
	if fresh := (&drawing{t: t, sub: sub}).drain(r); fresh.cols != 70 || fresh.next != uint64(len(r.all)) {
		t.Fatalf("a new viewer drew to %d at %d columns", fresh.next, fresh.cols)
	}
}

// Catches resizes piling up for a viewer that draws nothing, in its queue or in
// the history of their sizes, and a viewer that never hears the last of them.
func TestResizesNobodyDrawsStayBounded(t *testing.T) {
	h, r, d := paced(t)
	for i := range int32(20000) {
		r.resize(80+i%50, nil)
	}
	if queued := len(d.sub.queue); queued > terminalEvents+2 {
		t.Fatalf("%d events are queued for a viewer that draws nothing", queued)
	}
	if marks := len(h.controls[reelID].sizes.marks); marks != 1 {
		t.Fatalf("resizes with no output between them left %d marks", marks)
	}
	d.drain(r)
	ackTo(t, h, d.sub.client, d.next)
	if d.drain(r); d.cols != 80+19999%50 {
		t.Fatalf("the viewer ended at %d columns", d.cols)
	}
	for i := range int32(20000) {
		r.resize(80+i%50, nil)
		r.write([]byte("x"))
	}
	if marks := len(h.controls[reelID].sizes.marks); marks > maxSizeMarks {
		t.Fatalf("the history holds %d sizes", marks)
	}
}

// Catches held output merged into the live output still queued ahead of it,
// which would lose the sizes that came with it.
func TestOutputCarryingASizeIsNeverMerged(t *testing.T) {
	h, r, d := paced(t)
	r.resize(120, nil)
	r.flood(terminalWindow)
	r.write([]byte("held at 120"))
	r.resize(80, nil)
	r.write([]byte("at 80"))
	// This leaves less queued than a merge can hold, with the rest behind it.
	for d.next < terminalWindow-4*4096 {
		d.step(r)
	}
	ackTo(t, h, d.sub.client, d.next)
	merged := make(chan *qroutonv1.Event, 64)
	for held := (*qroutonv1.Event)(nil); held != nil || len(d.sub.queue) > 0; {
		event := held
		if event == nil {
			event = <-d.sub.queue
		}
		event, held, _ = mergeQueued(event, d.sub.queue)
		merged <- event
	}
	d.sub.queue = merged
	if d.drain(r); d.next != uint64(len(r.all)) || d.cols != 80 {
		t.Fatalf("drew to %d of %d at %d columns", d.next, len(r.all), d.cols)
	}
}
