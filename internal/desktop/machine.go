package desktop

import (
	"context"
	"sync"

	"github.com/kieranajp/qrouton/internal/config"
)

// MachineView is which machine this window shows, and the others it could.
type MachineView struct {
	// Host is empty for this computer.
	Host       string   `json:"host"`
	Recent     []string `json:"recent"`
	Connecting bool     `json:"connecting"`
	// Lost is why the host is out of reach, or empty.
	Lost string `json:"lost"`
}

// Machine replaces this window with one on another machine. The window itself
// never changes the machine it shows.
type Machine struct {
	host   string
	opener Opener
	// link is nil on this computer.
	link *remoteLink
	emit emitter
	quit func()

	mu     sync.Mutex
	cancel context.CancelFunc
}

func (m *Machine) View() MachineView {
	view := MachineView{Host: m.host, Recent: append([]string{}, config.RecentHosts()...)}
	if m.link != nil {
		view.Lost = m.link.message()
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	view.Connecting = m.cancel != nil
	return view
}

func (m *Machine) announce() { m.emit(machineEvent, m.View()) }

// Connect opens a window on host, or on this computer when host is empty, and
// quits this one once it is up. After an error this window carries on.
func (m *Machine) Connect(host string) error {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	m.mu.Lock()
	if m.cancel != nil {
		m.mu.Unlock()
		return ErrConnecting
	}
	m.cancel = cancel
	m.mu.Unlock()
	m.announce()
	if err := m.opener.Open(ctx, host); err != nil {
		m.mu.Lock()
		m.cancel = nil
		m.mu.Unlock()
		m.announce()
		return err
	}
	if host != "" {
		_ = config.RememberHost(host)
	}
	m.quit()
	return nil
}

func (m *Machine) Cancel() {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.cancel != nil {
		m.cancel()
	}
}

// Retry tries a lost host again at once.
func (m *Machine) Retry() {
	if m.link != nil {
		m.link.Retry()
	}
}

func (m *Machine) Forget(host string) error {
	defer m.announce()
	return config.ForgetHost(host)
}
