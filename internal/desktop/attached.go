package desktop

import (
	"sync"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
)

// terminals is this client's half of TerminalService. It remembers which
// terminals its page has mounted, and the size of a mount no event stream saw.
type terminals struct {
	qroutonv1.TerminalServiceClient

	mu      sync.Mutex
	mounted map[string]uint64
	marks   uint64
	pending map[string]*qroutonv1.TerminalSize
}

func newTerminals(client qroutonv1.TerminalServiceClient) *terminals {
	return &terminals{TerminalServiceClient: client, mounted: map[string]uint64{}, pending: map[string]*qroutonv1.TerminalSize{}}
}

func (t *terminals) mount(id string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.marks++
	t.mounted[id] = t.marks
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
	for id, at := range t.mounted {
		if at <= mark && !present[id] {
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

// holdPending keeps the size of a mount that no event stream saw.
func (t *terminals) holdPending(id string, size *qroutonv1.TerminalSize) {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.pending[id] = size
}

func (t *terminals) dropPending(id string) {
	t.mu.Lock()
	defer t.mu.Unlock()
	delete(t.pending, id)
}

// resizePending follows the page's resize of a terminal still pending.
func (t *terminals) resizePending(id string, size *qroutonv1.TerminalSize) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if _, ok := t.pending[id]; ok {
		t.pending[id] = size
	}
}

// takePending hands over every pending size.
func (t *terminals) takePending() map[string]*qroutonv1.TerminalSize {
	t.mu.Lock()
	defer t.mu.Unlock()
	taken := t.pending
	t.pending = map[string]*qroutonv1.TerminalSize{}
	return taken
}

// keepPending puts a size back unless a newer mount has recorded one.
func (t *terminals) keepPending(id string, size *qroutonv1.TerminalSize) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if _, ok := t.pending[id]; !ok {
		t.pending[id] = size
	}
}
