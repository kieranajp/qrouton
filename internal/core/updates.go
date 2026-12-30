package core

import (
	"cmp"
	"context"
	"net/http"
	"sync"
	"time"

	"github.com/kieranajp/qrouton/internal/updates"
)

// UpdateState is what a window draws its upgrade key from.
type UpdateState struct {
	Running string
	// Installed is the build on disk when it is not the one running.
	Installed string
	// Release is zero when none is newer than the build on disk.
	Release updates.Release
	// Problem is why the installed build cannot start.
	Problem    string
	Restarting bool
}

// Updates holds UpdateState, and checks for a release while a client that
// shows one is attached.
type Updates struct {
	client   *http.Client
	endpoint string
	every    time.Duration
	// wanted reports whether an attached client shows updates.
	wanted func() bool
	events Events

	arrived chan struct{}
	runs    sync.WaitGroup

	mu    sync.Mutex
	state UpdateState
	// latest is the newest release, whether or not it is on disk already.
	latest updates.Release
}

func newUpdates(version string, client *http.Client, wanted func() bool, events Events) *Updates {
	return &Updates{client: client, endpoint: updates.Endpoint, every: updates.Interval, wanted: wanted, events: events,
		arrived: make(chan struct{}, 1), state: UpdateState{Running: version}}
}

func (u *Updates) State() UpdateState {
	u.mu.Lock()
	defer u.mu.Unlock()
	return u.state
}

// SetInstalled names the build on disk when it is not the one running, and why
// it cannot start. Both are empty when there is nothing to say.
func (u *Updates) SetInstalled(build, problem string) {
	u.change(func(s *UpdateState) { s.Installed, s.Problem = build, problem })
}

// Arrived says a client has attached.
func (u *Updates) Arrived() {
	select {
	case u.arrived <- struct{}{}:
	default:
	}
}

// start checks until ctx ends. A build with no version never does.
func (u *Updates) start(ctx context.Context) {
	if u.State().Running == "" {
		return
	}
	u.runs.Go(func() { u.watch(ctx) })
}

// wait returns only once no check can still publish.
func (u *Updates) wait() { u.runs.Wait() }

// watch answers later arrivals from the last check until it is due again. One
// that failed is due at once.
func (u *Updates) watch(ctx context.Context) {
	var due time.Time
	timer := time.NewTimer(u.every)
	timer.Stop()
	defer timer.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-u.arrived:
		case <-timer.C:
		}
		if !u.wanted() || time.Now().Before(due) {
			continue
		}
		next := time.Now().Add(u.every)
		if u.check(ctx) {
			due = next
		}
		timer.Reset(time.Until(next))
	}
}

func (u *Updates) check(ctx context.Context) bool {
	release, err := updates.Latest(ctx, u.client, u.endpoint, u.State().Running)
	if err != nil {
		return false
	}
	u.change(func(*UpdateState) { u.latest = release })
	return true
}

// change publishes under the lock, so events arrive in the order of the states.
func (u *Updates) change(edit func(*UpdateState)) {
	u.mu.Lock()
	defer u.mu.Unlock()
	next := u.state
	edit(&next)
	next.Release = updates.Release{}
	if u.latest.Outdates(cmp.Or(next.Installed, next.Running)) {
		next.Release = u.latest
	}
	if next == u.state {
		return
	}
	u.state = next
	u.events.Update(next)
}
