package desktop

import (
	"context"
	"sync"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/remote"
)

// MachineView is which machine this window shows, and the others it could.
type MachineView struct {
	// Host is empty for this computer.
	Host       string   `json:"host"`
	Recent     []string `json:"recent"`
	Connecting bool     `json:"connecting"`
	// Lost is why the host is out of reach, or empty.
	Lost string `json:"lost"`
	// Question is ssh's, word for word, while it waits for an answer.
	Question string `json:"question"`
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

	// turn is held by the one attempt that may ask, until its ssh has gone.
	turn sync.Mutex

	mu         sync.Mutex
	connecting bool
	cancel     context.CancelFunc
	// question and its answers are set while ssh waits.
	question string
	answers  chan string
}

// begin takes over from a Retry that may ask, but never from a Connect. No
// question or answer can then cross from one attempt to another.
func (m *Machine) begin(ctx context.Context, connect bool) (context.Context, func(), error) {
	ctx, cancel := context.WithCancel(ctx)
	m.mu.Lock()
	if m.connecting {
		m.mu.Unlock()
		cancel()
		return nil, nil, ErrConnecting
	}
	if m.cancel != nil {
		m.cancel()
	}
	m.connecting, m.cancel = connect, cancel
	m.mu.Unlock()
	m.turn.Lock()
	return ctx, func() {
		cancel()
		if connect {
			m.mu.Lock()
			m.connecting = false
			m.mu.Unlock()
		}
		m.turn.Unlock()
	}, nil
}

func (m *Machine) View() MachineView {
	view := MachineView{Host: m.host, Recent: append([]string{}, config.RecentHosts()...)}
	if m.link != nil {
		view.Lost = m.link.message()
	}
	m.mu.Lock()
	defer m.mu.Unlock()
	view.Connecting, view.Question = m.connecting, m.question
	return view
}

// quitWith ends an attempt with the window, which nobody is left to answer or see.
func (m *Machine) quitWith(stop func(), r renderer) func() {
	m.quit = quitter(func() {
		m.Cancel()
		stop()
	}, r)
	return m.quit
}

func (m *Machine) announce() { m.emit(machineEvent, m.View()) }

// Connect opens a window on host, or on this computer when host is empty, and
// quits this one once it is up. After an error this window carries on.
func (m *Machine) Connect(host string) error {
	ctx, end, err := m.begin(context.Background(), true)
	if err != nil {
		return err
	}
	m.announce()
	if err := m.open(ctx, host); err != nil {
		end()
		m.announce()
		return err
	}
	defer end()
	if host != "" {
		_ = config.RememberHost(host)
	}
	m.quit()
	return nil
}

func (m *Machine) open(ctx context.Context, host string) error {
	if host == "" {
		return m.opener.Open(ctx, host, "")
	}
	asker, stop, err := remote.Listen(ctx, m.ask)
	if err != nil {
		return err
	}
	defer stop()
	return m.opener.Open(ctx, host, asker)
}

// ask shows ssh's question until the user answers it, the attempt ends or ssh goes.
func (m *Machine) ask(ctx context.Context, question string) (string, bool) {
	answers := make(chan string, 1)
	m.waitFor(question, answers)
	defer m.waitFor("", nil)
	select {
	case answer := <-answers:
		return answer, true
	case <-ctx.Done():
		return "", false
	}
}

func (m *Machine) waitFor(question string, answers chan string) {
	m.mu.Lock()
	m.question, m.answers = question, answers
	m.mu.Unlock()
	m.announce()
}

// Answer passes the user's words to ssh. They are never kept or logged.
func (m *Machine) Answer(text string) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.answers != nil {
		m.answers <- text
		m.answers = nil
	}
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
		m.Cancel()
		m.turn.Lock()
		m.turn.Unlock()
		m.link.Retry()
	}
}

func (m *Machine) Forget(host string) error {
	defer m.announce()
	return config.ForgetHost(host)
}
