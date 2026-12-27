package core

import (
	"bytes"
	"sync"
)

// outputStream is a terminal's output: what it retains and what it emits, kept
// in one order so a replay ends exactly where the next live output begins.
type outputStream struct {
	mu      sync.Mutex
	ring    *Ring
	modes   *modeTracker
	retired bool
}

func newOutputStream(limit int) *outputStream {
	return &outputStream{ring: NewRing(limit), modes: newModeTracker()}
}

// publish copies b, because the pump reads its next chunk into the same buffer
// while a client may still hold this one.
func (s *outputStream) publish(b []byte, emit func(Output)) {
	s.mu.Lock()
	defer s.mu.Unlock()
	offset := s.ring.Write(b)
	s.modes.write(b, offset, uint64(s.ring.limit))
	emit(Output{Data: bytes.Clone(b), Offset: offset})
}

// attach hands deliver the replay from offset from, or the whole ring when from
// is nil, while no live output can pass it. An error from deliver means it
// delivered nothing.
func (s *outputStream) attach(from *uint64, deliver func(Output) error) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.retired {
		return ErrNotFound
	}
	out := Output{Replay: true, Modes: s.modes.sequence()}
	if from == nil {
		// Since(0) is the whole ring whether or not it has wrapped.
		out.Data, out.Offset, _ = s.ring.Since(0)
	} else {
		out.Data, out.Offset, out.Reset = s.ring.Since(*from)
	}
	return deliver(out)
}

// catchUp runs fill while no live output, exit or replay can pass it.
func (s *outputStream) catchUp(exit func() (*int, error), fill Fill) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.retired {
		return ErrNotFound
	}
	code, err := exit()
	if err != nil {
		return err
	}
	fill(func(from uint64, limit int) (Output, bool) {
		data, start, more := s.ring.Next(from, limit)
		out := Output{Data: data, Offset: start, Reset: start != from, ExitCode: code}
		if out.Reset {
			out.Modes = s.modes.beforeRing
		}
		return out, more
	})
	return nil
}

func (s *outputStream) ordered(f func()) {
	s.mu.Lock()
	defer s.mu.Unlock()
	f()
}

// retire closes the same gate as attach. A replay already in flight cannot
// register a new observer after the hub has forgotten this terminal.
func (s *outputStream) retire(events Events, id string) {
	s.ordered(func() {
		s.retired = true
		events.TerminalRetired(id)
	})
}
