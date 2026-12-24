package desktop

import (
	"context"
	"errors"
	"fmt"
	"net"
	"sync"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/remote"
	"google.golang.org/grpc"
	"google.golang.org/grpc/backoff"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

const (
	hostPause     = time.Second
	mismatchPause = 30 * time.Second
	hostAttempt   = 30 * time.Second
)

// hostConnect gives each attempt long enough for the user to answer ssh.
var hostConnect = grpc.ConnectParams{
	Backoff:           backoff.Config{BaseDelay: time.Second, Multiplier: 1.6, Jitter: 0.2, MaxDelay: 30 * time.Second},
	MinConnectTimeout: 3 * time.Minute,
}

// remoteLink keeps a window on its one host. gRPC does the retrying, and the
// link holds what to tell the user meanwhile.
type remoteLink struct {
	pageHooks
	host   string
	redial func()
	// changed runs after what the link says has changed.
	changed func()
	// asker takes the first connection's questions, and ask those after Retry.
	asker string
	ask   remote.Ask
	again chan struct{}

	mu sync.Mutex
	// first is the connection opened before there was a client to use it.
	first net.Conn
	// clicked lets the next attempt ask, because the user pressed Retry.
	clicked bool
	// failure is why the last attempt failed. A refused sign-in is not repeated
	// until Retry, since servers block an address that keeps failing.
	failure error
	// lost is what the lost link says, or empty while the window is attached.
	lost string
}

var _ link = (*remoteLink)(nil)

func newRemoteLink(host string, page pageHooks, changed func()) *remoteLink {
	return &remoteLink{pageHooks: page, host: host, changed: changed, redial: func() {}, again: make(chan struct{}, 1)}
}

// dialHost opens ssh before it makes a client, so a failure is ssh's own.
func dialHost(link *remoteLink, version string, emit emitter, local core.Client) (*workbenchClient, error) {
	first, err := remote.Open(context.Background(), link.host, link.asker)
	if err != nil {
		return nil, err
	}
	link.first = first
	conn, err := api.Dial(link.dial, hostConnect)
	if err != nil {
		return nil, err
	}
	link.redial = conn.ResetConnectBackoff
	in, err := attachClient(conn, func() { _ = conn.Close() }, version, emit, local, link)
	if status.Code(err) == codes.FailedPrecondition {
		return nil, link.mismatch(err)
	}
	return in, api.FromStatus(err)
}

func (l *remoteLink) dial(ctx context.Context) (net.Conn, error) {
	l.mu.Lock()
	first, failure, clicked := l.first, l.failure, l.clicked
	l.first, l.clicked = nil, false
	l.mu.Unlock()
	if first != nil {
		return first, nil
	}
	if !clicked && errors.Is(failure, remote.ErrRefused) {
		return nil, failure
	}
	if failure == nil {
		l.sayLost()
	}
	conn, err := l.open(ctx, clicked)
	if errors.Is(err, context.Canceled) {
		return nil, err
	}
	if errors.Is(err, context.DeadlineExceeded) {
		err = fmt.Errorf(hostSlowFormat, l.host)
	}
	l.mu.Lock()
	defer l.mu.Unlock()
	l.failure = err
	return conn, err
}

func (l *remoteLink) open(ctx context.Context, clicked bool) (net.Conn, error) {
	if !clicked {
		ctx, cancel := context.WithTimeout(ctx, hostAttempt)
		defer cancel()
		return remote.Open(ctx, l.host, "")
	}
	ctx, cancel := context.WithCancel(ctx)
	defer cancel()
	asker, stop, err := remote.Listen(ctx, func(ctx context.Context, question string) (string, bool) {
		answer, ok := l.ask(ctx, question)
		// ssh would only ask again, unless it was ssh that gave up on the question.
		if !ok && ctx.Err() == nil {
			cancel()
		}
		return answer, ok
	})
	if err != nil {
		return nil, err
	}
	defer stop()
	return remote.Open(ctx, l.host, asker)
}

func (l *remoteLink) attached() {
	l.mu.Lock()
	l.clicked = false
	l.mu.Unlock()
	l.say("")
}

// stopped has nothing to add. The next relay says that no daemon is running.
func (l *remoteLink) stopped() {}

func (l *remoteLink) recover(ctx context.Context, err error) {
	wait := hostPause
	switch status.Code(err) {
	case codes.Unavailable:
		l.mu.Lock()
		failure := l.failure
		l.mu.Unlock()
		if failure != nil {
			l.say(failure.Error())
		}
	case codes.FailedPrecondition:
		l.say(l.mismatch(err).Error())
		wait = mismatchPause
	default:
		return
	}
	select {
	case <-ctx.Done():
	case <-l.again:
	case <-time.After(wait):
	}
}

// Retry tries at once, even after a refusal, and lets ssh ask.
func (l *remoteLink) Retry() {
	l.mu.Lock()
	l.clicked = true
	l.mu.Unlock()
	l.sayLost()
	l.redial()
	select {
	case l.again <- struct{}{}:
	default:
	}
}

func (l *remoteLink) mismatch(err error) error {
	return fmt.Errorf(hostMismatchFormat, l.host, api.FromStatus(err))
}

func (l *remoteLink) sayLost() { l.say(fmt.Sprintf(hostLostFormat, l.host)) }

func (l *remoteLink) say(text string) {
	l.mu.Lock()
	news := l.lost != text
	l.lost = text
	l.mu.Unlock()
	if news {
		l.changed()
	}
}

func (l *remoteLink) message() string {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.lost
}
