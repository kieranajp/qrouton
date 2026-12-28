package link

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
)

// Follower is a holder that a person or a script is running.
type Follower struct {
	Host, Build string
	// Check ends once the sign-in has worked.
	Check bool
	// Terminal is nil when there is nobody to ask.
	Terminal *Terminal
	Out, Err io.Writer
}

// Follow signs in and holds the link until ctx ends, which is no error, or the
// link stops.
func (f Follower) Follow(ctx context.Context, h *Holder) error {
	ctx, cancel := context.WithCancel(ctx)
	asking := &asking{terminal: f.Terminal, out: f.Err, holder: h}
	defer asking.end()
	defer cancel()

	var trying, wasUp bool
	var last Event
	for first := true; ; first = false {
		var e Event
		var ok bool
		select {
		case <-ctx.Done():
			return nil
		case err := <-asking.failed():
			return err
		case e, ok = <-h.Events():
		}
		if !ok {
			return ErrEnded
		}
		switch e.Kind {
		case KindOutput:
			_, _ = f.Err.Write(e.Output)
			continue
		case KindQuestion:
			asking.begin(ctx, e)
			continue
		case KindWithdrawn:
			asking.end()
			continue
		}
		// A check asks even a link that is up, whose daemon may have changed.
		if first && (f.Check || e.State != Up) {
			trying = true
			if err := h.Send(Request{Verb: Try, Ask: f.Terminal != nil}); err != nil {
				return ErrEnded
			}
			continue
		}
		// Until this holder's own attempt ends, a failure is somebody else's.
		if trying && !e.Tried && (f.Check || e.State != Up) {
			continue
		}
		trying = false
		again := e.State == last.State && e.Text == last.Text
		last = e
		switch {
		case e.State == Up && !again:
			if f.Check {
				fmt.Fprintf(f.Out, connectedFormat, f.Host, e.Build)
				return nil
			}
			fmt.Fprintf(f.Err, connectedFormat, f.Host, e.Build)
			if !wasUp {
				fmt.Fprintln(f.Out, e.Socket)
			}
			wasUp = true
		case e.State == Stopped, e.State == Retrying && !wasUp:
			return &StoppedError{Reason: e.Reason, Text: f.explain(e)}
		case e.State == Retrying && !again:
			if e.Own {
				fmt.Fprintln(f.Err, e.Text)
			}
			fmt.Fprintf(f.Err, againFormat, f.Host)
		}
	}
}

// explain says only what ssh has not already printed.
func (f Follower) explain(e Event) string {
	switch {
	case (e.Reason == Refused || e.Reason == HostKey) && f.Terminal == nil:
		return nobodyToAsk
	case !e.Own:
		return ""
	case e.Reason == Version && e.Build != "":
		return fmt.Sprintf(versionFormat, f.Host, e.Build, f.Build) + " " + e.Text
	}
	return e.Text
}

// asking is the question on the terminal, if there is one.
type asking struct {
	terminal *Terminal
	out      io.Writer
	holder   *Holder
	cancel   context.CancelFunc
	done     chan struct{}
	err      chan error
}

func (a *asking) failed() <-chan error { return a.err }

func (a *asking) begin(ctx context.Context, e Event) {
	a.end()
	if a.terminal == nil {
		return
	}
	ctx, a.cancel = context.WithCancel(ctx)
	done, failed := make(chan struct{}), make(chan error, 1)
	a.done, a.err = done, failed
	go func() {
		defer close(done)
		answer, err := a.terminal.Ask(ctx, a.out, e.Question)
		if err == nil {
			err = a.holder.Send(Request{Verb: Answer, ID: e.ID, Text: answer})
		}
		if err != nil && ctx.Err() == nil {
			failed <- err
		}
	}()
}

// end returns once the terminal is as the question found it.
func (a *asking) end() {
	if a.done == nil {
		return
	}
	a.cancel()
	<-a.done
	a.done = nil
}

// Pass joins a holder to a program that speaks its messages, until the program
// closes in or ctx ends. The program sends its own try.
func Pass(ctx context.Context, h *Holder, in io.Reader, out io.Writer) error {
	ended := make(chan error, 1)
	go func() {
		for decoder := json.NewDecoder(in); ; {
			var r Request
			if err := decoder.Decode(&r); errors.Is(err, io.EOF) {
				ended <- nil
				return
			} else if err != nil {
				ended <- ErrRequest
				return
			}
			if h.Send(r) != nil {
				return
			}
		}
	}()
	encoder := json.NewEncoder(out)
	for {
		select {
		case <-ctx.Done():
			return nil
		case err := <-ended:
			return err
		case e, ok := <-h.Events():
			if !ok {
				return ErrEnded
			}
			if err := encoder.Encode(e); err != nil {
				return err
			}
		}
	}
}
