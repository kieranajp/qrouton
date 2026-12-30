package desktop

import (
	"context"
	"net/http"
	"sync"
	"time"

	"github.com/kieranajp/qrouton/internal/updates"
)

// UpdateStatus is what the page draws the button from. Command is set on
// darwin, URL everywhere else; Available is false unless a newer release
// was found.
type UpdateStatus struct {
	Available bool   `json:"available"`
	Current   string `json:"current"`
	Latest    string `json:"latest"`
	Command   string `json:"command"`
	URL       string `json:"url"`
}

// Updates is a Wails service reporting whether the running build is outdated.
// An empty version turns it off: watch never requests, and Status stays at
// its zero-update default.
type Updates struct {
	mu       sync.RWMutex
	status   UpdateStatus
	version  string
	emit     emitter
	client   *http.Client
	endpoint string
}

func newUpdates(version string, emit emitter, client *http.Client, endpoint string) *Updates {
	return &Updates{version: version, emit: emit, client: client, endpoint: endpoint, status: UpdateStatus{Current: version}}
}

func (u *Updates) Status() UpdateStatus {
	u.mu.RLock()
	defer u.mu.RUnlock()
	return u.status
}

// watch checks once, then on the given interval, until ctx is cancelled.
func (u *Updates) watch(ctx context.Context, interval time.Duration) {
	if u.version == "" {
		return
	}
	u.check(ctx)
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
			u.check(ctx)
		}
	}
}

// check leaves the status untouched on any network error, non-200, or
// unparseable body — a failed check must never look like "no update".
func (u *Updates) check(ctx context.Context) {
	release, found, err := updates.Newer(ctx, u.client, u.endpoint, u.version)
	if err != nil || !found {
		return
	}
	u.setStatus(UpdateStatus{Available: true, Current: u.version, Latest: release.Version, Command: release.Command, URL: release.URL})
}

func (u *Updates) setStatus(next UpdateStatus) {
	u.mu.Lock()
	if u.status == next {
		u.mu.Unlock()
		return
	}
	u.status = next
	u.mu.Unlock()
	u.emit(updateEvent, next)
}
