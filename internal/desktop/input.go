package desktop

import (
	"context"
	"errors"
	"log"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
)

// input is one thing the page asked of a terminal, waiting its turn.
type input struct {
	// send delivers it under a grant, or is nil when holding is all it asks.
	send func(ctx context.Context, held grant) error
	// reply is the terminal's own answer to a program, which only the holder gives.
	reply bool
	// under is the grant a reply was queued under, and the only one it goes out under.
	under grant
	// done takes the outcome, or is nil when nobody waits for it.
	done chan<- error
}

// queue lines one input up behind the others for its terminal.
func (t *terminals) queue(id string, in input) error {
	t.mu.Lock()
	defer t.mu.Unlock()
	m := t.mounted[id]
	if m == nil {
		return api.ErrNoControl
	}
	if in.reply {
		if m.generation == 0 {
			return nil
		}
		in.under = m.grant
	}
	m.inputs = append(m.inputs, in)
	if len(m.inputs) == 1 {
		go t.drain(m, id)
	}
	return nil
}

func (t *terminals) drain(m *mount, id string) {
	for {
		in, ok := t.head(m, id)
		if !ok {
			return
		}
		err := t.deliver(m, id, in)
		if in.done != nil {
			in.done <- err
		} else if err != nil {
			log.Printf(inputLostLogFormat, id, err)
		}
		if !t.advance(m) {
			return
		}
	}
}

// head is the input whose turn it is. A mount that has gone drops all of its
// own, since another daemon reuses the same terminal ids.
func (t *terminals) head(m *mount, id string) (input, bool) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.mounted[id] == m {
		return m.inputs[0], true
	}
	for _, in := range m.inputs {
		if in.done != nil {
			in.done <- api.ErrNoControl
		}
	}
	m.inputs = nil
	return input{}, false
}

func (t *terminals) advance(m *mount) (more bool) {
	t.mu.Lock()
	defer t.mu.Unlock()
	m.inputs = m.inputs[1:]
	return len(m.inputs) > 0
}

// deliver sends a second time only after ErrNoControl, the one refusal that
// proves the terminal never got the first.
func (t *terminals) deliver(m *mount, id string, in input) error {
	ctx := context.Background()
	if in.reply {
		held := t.held(m, id)
		if held != in.under {
			return nil
		}
		if err := in.send(ctx, held); !errors.Is(err, api.ErrNoControl) {
			return err
		}
		t.lost(m, held)
		return nil
	}
	for resent := false; ; resent = true {
		held, err := t.hold(ctx, m, id)
		if err != nil || in.send == nil {
			return err
		}
		if err = in.send(ctx, held); !errors.Is(err, api.ErrNoControl) || resent {
			return err
		}
		t.lost(m, held)
	}
}

// hold makes this window the terminal's driver, at its own size, if it is not.
func (t *terminals) hold(ctx context.Context, m *mount, id string) (grant, error) {
	if held := t.held(m, id); held.generation != 0 {
		return held, nil
	}
	m.calls.Lock()
	defer m.calls.Unlock()
	held := t.held(m, id)
	if held.generation != 0 {
		return held, nil
	}
	if held.lifetime == "" {
		return grant{}, api.ErrNoControl
	}
	held, err := t.acquire(ctx, m, id, held.lifetime, true)
	return held, api.FromStatus(err)
}

// held is m's grant, or none once another mount has taken id over.
func (t *terminals) held(m *mount, id string) grant {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.mounted[id] != m {
		return grant{}
	}
	return m.grant
}

// lost drops a grant the daemon has refused, unless a newer one has come.
func (t *terminals) lost(m *mount, refused grant) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if m.grant == refused {
		m.generation = 0
	}
}

func (t *terminals) write(id, encoded string, reply bool) error {
	data, err := decodeInput(encoded)
	if err != nil {
		return err
	}
	return t.queue(id, input{reply: reply, send: func(ctx context.Context, held grant) error {
		_, err := t.Write(ctx, &qroutonv1.WriteRequest{TerminalId: id, Data: data, Lifetime: held.lifetime, Generation: held.generation})
		return api.FromStatus(err)
	}})
}

func (t *terminals) take(id string) error { return t.queue(id, input{}) }

// await queues send as typing and waits for its outcome.
func (t *terminals) await(id string, send func(context.Context, grant) error) error {
	done := make(chan error, 1)
	if err := t.queue(id, input{send: send, done: done}); err != nil {
		return err
	}
	return <-done
}
