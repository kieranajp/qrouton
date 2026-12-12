package desktop

import (
	"context"
	"sync"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
)

// terminals is this client's half of TerminalService. It remembers which
// terminals its page has mounted.
type terminals struct {
	qroutonv1.TerminalServiceClient

	mu      sync.Mutex
	mounted map[string]*mount
	marks   uint64
}

func newTerminals(client qroutonv1.TerminalServiceClient) *terminals {
	return &terminals{TerminalServiceClient: client, mounted: map[string]*mount{}}
}

func (t *terminals) mount(id string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.marks++
	m := t.mounted[id]
	if m == nil {
		m = &mount{}
		t.mounted[id] = m
	}
	m.at = t.marks
}

func (t *terminals) unmount(id string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	delete(t.mounted, id)
}

// mountMark is taken before listing the core's terminals, so mountedOf can tell
// a mount the listing predates from one it may simply not have seen.
func (t *terminals) mountMark() uint64 {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.marks
}

// mountedOf forgets the mounts that predate mark and are absent from listed,
// since those terminals have closed, and returns a copy of which listed
// terminals the page has mounted. The copy is the caller's to read unlocked.
func (t *terminals) mountedOf(mark uint64, listed []*qroutonv1.SessionTerminal) map[string]bool {
	t.mu.Lock()
	defer t.mu.Unlock()
	present := map[string]bool{}
	for _, terminal := range listed {
		present[terminal.GetTerminalId()] = true
	}
	for id, m := range t.mounted {
		if m.at <= mark && !present[id] {
			delete(t.mounted, id)
		}
	}
	mounted := map[string]bool{}
	for id := range present {
		if _, ok := t.mounted[id]; ok {
			mounted[id] = true
		}
	}
	return mounted
}

type mount struct {
	at uint64
	grant
	pending *qroutonv1.TerminalSize
}

type grant struct {
	lifetime             string
	generation, revision uint64
}

func (t *terminals) current(id string) mount {
	t.mu.Lock()
	defer t.mu.Unlock()
	if m := t.mounted[id]; m != nil {
		return *m
	}
	return mount{}
}

// A delayed stream notification can follow an acquire reply, or a late
// reply can follow a takeover. Keep the newer of the two.
func (t *terminals) remember(id, lifetime string, generation, revision uint64) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if m := t.mounted[id]; m != nil && (m.lifetime != lifetime || m.revision <= revision) {
		m.grant = grant{lifetime, generation, revision}
	}
}

// A normal quit yields immediately. A broken connection still has its grace period.
func (t *terminals) detachAll() {
	t.mu.Lock()
	var requests []*qroutonv1.DetachRequest
	for id, m := range t.mounted {
		if m.lifetime != "" {
			requests = append(requests, &qroutonv1.DetachRequest{TerminalId: id, Lifetime: m.lifetime})
		}
	}
	t.mu.Unlock()
	ctx, cancel := context.WithTimeout(context.Background(), time.Second)
	defer cancel()
	for _, req := range requests {
		_, _ = t.Detach(ctx, req)
	}
}
