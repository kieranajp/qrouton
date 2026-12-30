package link

import (
	"context"
	"encoding/json"
	"errors"
	"net"
	"os"
	"syscall"
	"time"

	"github.com/kieranajp/qrouton/internal/workbench"
)

// answerWait is how long a link has to greet a holder.
const answerWait = 10 * time.Second

// Holder keeps a link up until it closes, or its process ends.
type Holder struct {
	conn    net.Conn
	events  chan Event
	closed  chan struct{}
	encoder *json.Encoder
}

// Starter starts a link process, and returns once it listens.
type Starter func(ctx context.Context, files workbench.LinkFiles) error

// Join finds the link to host, or starts one. It does not sign in.
func Join(ctx context.Context, host string, start Starter) (*Holder, error) {
	files, err := workbench.NewLinkFiles(Format, host)
	if err != nil {
		return nil, err
	}
	var h *Holder
	err = files.WithLock(ctx, func() error {
		if h, err = join(ctx, files); !absent(err) {
			return err
		}
		files.Clear()
		if err := start(ctx, files); err != nil {
			if ctx.Err() != nil {
				_ = os.Remove(files.Log)
			}
			files.Remove()
			return err
		}
		h, err = join(ctx, files)
		return err
	})
	return h, err
}

// JoinUp holds a link that is already up, and gives the socket that reaches its
// daemon. It never starts a link or signs in.
func JoinUp(ctx context.Context, host string) (*Holder, string, error) {
	h, err := Join(ctx, host, func(context.Context, workbench.LinkFiles) error { return ErrDown })
	if err != nil {
		return nil, "", err
	}
	if first := <-h.Events(); first.State == Up {
		return h, first.Socket, nil
	}
	h.Close()
	return nil, "", ErrDown
}

// absent reports that no process listens, so that another may start.
func absent(err error) bool {
	return errors.Is(err, syscall.ECONNREFUSED) || errors.Is(err, os.ErrNotExist)
}

// join returns once the link has counted this holder, which is what makes it
// safe to let go of the lock.
func join(ctx context.Context, files workbench.LinkFiles) (*Holder, error) {
	conn, err := net.Dial("unix", files.Status)
	if err != nil {
		return nil, err
	}
	h := &Holder{conn: conn, events: make(chan Event), closed: make(chan struct{}), encoder: json.NewEncoder(conn)}
	decoder := json.NewDecoder(conn)
	_ = conn.SetReadDeadline(time.Now().Add(answerWait))
	stop := context.AfterFunc(ctx, func() { _ = conn.Close() })
	defer stop()
	var first Event
	if err := decoder.Decode(&first); err != nil {
		_ = conn.Close()
		return nil, ErrSilent
	}
	_ = conn.SetReadDeadline(time.Time{})
	go h.read(first, decoder)
	return h, nil
}

func (h *Holder) read(next Event, decoder *json.Decoder) {
	defer close(h.events)
	for {
		select {
		case h.events <- next:
		case <-h.closed:
			return
		}
		next = Event{}
		if decoder.Decode(&next) != nil {
			return
		}
	}
}

// Events starts with the link's state, and closes when the link has gone.
func (h *Holder) Events() <-chan Event { return h.events }

func (h *Holder) Send(r Request) error { return h.encoder.Encode(r) }

// Close lets go of the link. It is called once.
func (h *Holder) Close() {
	close(h.closed)
	_ = h.conn.Close()
}
