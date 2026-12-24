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

func (t *terminals) mount(id string, size *qroutonv1.TerminalSize) *mount {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.marks++
	m := t.mounted[id]
	if m == nil {
		m = &mount{}
		t.mounted[id] = m
	}
	m.at, m.size = t.marks, size
	return m
}

func (t *terminals) resized(id string, size *qroutonv1.TerminalSize) *mount {
	t.mu.Lock()
	defer t.mu.Unlock()
	m := t.mounted[id]
	if m != nil {
		m.size = size
	}
	return m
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
	// calls serialises the calls that drive this terminal, so each sends the
	// newest size and none undoes a later one.
	calls sync.Mutex

	at uint64
	grant
	// size is what the page last asked for, kept while another client drives.
	size *qroutonv1.TerminalSize
	// sent is the size the core has from this client's current grant.
	sent *qroutonv1.TerminalSize
	// inputs starts with the one being sent, and one goroutine drains it.
	inputs []input
}

type grant struct {
	lifetime             string
	generation, revision uint64
}

func (t *terminals) current(id string) grant {
	t.mu.Lock()
	defer t.mu.Unlock()
	if m := t.mounted[id]; m != nil {
		return m.grant
	}
	return grant{}
}

func (t *terminals) mounting(id string) *mount {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.mounted[id]
}

func (t *terminals) wanted(m *mount) (size *qroutonv1.TerminalSize, held grant, settled bool) {
	t.mu.Lock()
	defer t.mu.Unlock()
	return m.size, m.grant, m.generation != 0 && m.sent == m.size
}

func (t *terminals) applied(m *mount, size *qroutonv1.TerminalSize) {
	t.mu.Lock()
	defer t.mu.Unlock()
	m.sent = size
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

// forget drops every mount, since another daemon reuses the same terminal ids.
func (t *terminals) forget() {
	t.mu.Lock()
	defer t.mu.Unlock()
	clear(t.mounted)
}

// farewellTimeout bounds each goodbye to a daemon that may not be listening.
const farewellTimeout = time.Second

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
	ctx, cancel := context.WithTimeout(context.Background(), farewellTimeout)
	defer cancel()
	for _, req := range requests {
		_, _ = t.Detach(ctx, req)
	}
}
