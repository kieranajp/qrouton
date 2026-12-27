package desktop

import (
	"context"
	"errors"
	"log"
	"sync/atomic"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

const (
	// maxRevivals bounds the daemons a window starts, so one that crashes as
	// it boots is not started for ever.
	maxRevivals = 3
	// steadyAfter is how long a daemon must hold before its predecessors' deaths
	// are forgotten.
	steadyAfter    = time.Minute
	revivalBackoff = time.Second
	// searchInterval paces a window that has stopped starting daemons but
	// still takes one the user starts.
	searchInterval = 2 * time.Second
)

// Reviver is the launcher's own path to a daemon.
type Reviver interface {
	// Find names the control socket of a daemon already serving.
	Find() (socket string, ok bool)
	// Revive takes the running daemon, or starts one and waits for it.
	Revive(ctx context.Context) (socket string, err error)
}

// link is what the translator tells of its connection, and asks for the next.
type link interface {
	attached()
	stopped()
	// recover answers a failed subscribe, and returns once it is worth trying again.
	recover(ctx context.Context, err error)
	page() pageHooks
}

type pageHooks struct {
	alert func(text string)
	// reborn runs once a window is attached to a daemon other than its last.
	reborn func()
}

func (h pageHooks) page() pageHooks { return h }

// daemonLink follows the workbench from one daemon to the next. Only the
// translator's goroutine calls it, apart from path.
type daemonLink struct {
	pageHooks
	reviver Reviver
	socket  atomic.Pointer[string]
	// redial drops the wait before the next connection attempt.
	redial func()

	revivals int
	// connected is zero until the current daemon has taken a stream.
	connected time.Time
	gaveUp    bool
	// halted is a daemon the user stopped, until the next one.
	halted bool
}

func newDaemonLink(socket string, reviver Reviver, alert func(string), reborn func()) *daemonLink {
	l := &daemonLink{pageHooks: pageHooks{alert: alert, reborn: reborn}, reviver: reviver, redial: func() {}}
	l.socket.Store(&socket)
	return l
}

func (l *daemonLink) path() string { return *l.socket.Load() }

func (l *daemonLink) use(socket string) {
	l.socket.Store(&socket)
	l.redial()
}

func (l *daemonLink) attached() {
	l.connected = time.Now()
	if l.halted {
		l.halted, l.gaveUp = false, false
	}
}

// stopped says once that the user stopped the daemon, and starts no other. It
// forgets the connection, or a steady one would excuse the next start.
func (l *daemonLink) stopped() {
	if l.halted {
		return
	}
	l.halted, l.gaveUp, l.connected = true, false, time.Time{}
	l.giveUp(stoppedDaemonAlert)
}

func (l *daemonLink) recover(ctx context.Context, err error) {
	if l.reviver == nil || ctx.Err() != nil {
		return
	}
	if errors.Is(api.FromStatus(err), api.ErrWorkbenchStopped) {
		l.stopped()
	}
	switch status.Code(err) {
	case codes.Unavailable:
	case codes.FailedPrecondition:
		l.giveUp(incompatibleDaemonAlert)
		l.search(ctx)
		return
	default:
		return
	}
	if !l.connected.IsZero() && time.Since(l.connected) >= steadyAfter {
		l.revivals, l.gaveUp = 0, false
	}
	if socket, ok := l.reviver.Find(); ok {
		l.use(socket)
		return
	}
	if l.gaveUp {
		l.search(ctx)
		return
	}
	if l.revivals == maxRevivals {
		l.giveUp(crashingDaemonAlert)
		return
	}
	if !pause(ctx, time.Duration(l.revivals)*revivalBackoff) {
		return
	}
	l.revivals++
	l.connected = time.Time{}
	log.Printf(revivingLogFormat, l.revivals, maxRevivals)
	socket, err := l.reviver.Revive(ctx)
	switch {
	case ctx.Err() != nil:
	case err == nil:
		l.use(socket)
	case errors.Is(err, api.ErrWorkbenchStopped):
		l.stopped()
	default:
		log.Printf(reviveFailedLogFormat, err)
		if l.revivals == maxRevivals {
			l.giveUp(failedDaemonAlert + api.FromStatus(err).Error())
		}
	}
}

func (l *daemonLink) giveUp(text string) {
	if l.gaveUp {
		return
	}
	l.gaveUp = true
	log.Print(text)
	l.alert(text)
}

// search waits, then takes whichever daemon has turned up.
func (l *daemonLink) search(ctx context.Context) {
	if !pause(ctx, searchInterval) {
		return
	}
	if socket, ok := l.reviver.Find(); ok {
		l.use(socket)
	}
}

func pause(ctx context.Context, wait time.Duration) bool {
	if wait == 0 {
		return ctx.Err() == nil
	}
	select {
	case <-ctx.Done():
		return false
	case <-time.After(wait):
		return true
	}
}
