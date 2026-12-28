package link

import (
	"encoding/json"
	"net"
	"sync"
)

// outputKept bounds what waits for a holder that has stopped reading, such as
// one suspended by its shell. Only ssh's output is ever dropped.
const outputKept = 4 << 20

// member is one holder, seen from the link.
type member struct {
	conn net.Conn

	mu     sync.Mutex
	ready  *sync.Cond
	queue  []Event
	output int
	gone   bool
}

func newMember(conn net.Conn) *member {
	m := &member{conn: conn}
	m.ready = sync.NewCond(&m.mu)
	return m
}

// send never blocks.
func (m *member) send(e Event) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.gone || m.output+len(e.Output) > outputKept {
		return
	}
	e.Format = Format
	m.output += len(e.Output)
	m.queue = append(m.queue, e)
	m.ready.Signal()
}

// write sends the queue until the holder has gone.
func (m *member) write() {
	encoder := json.NewEncoder(m.conn)
	for {
		m.mu.Lock()
		for len(m.queue) == 0 && !m.gone {
			m.ready.Wait()
		}
		if m.gone {
			m.mu.Unlock()
			return
		}
		next := m.queue[0]
		m.queue = m.queue[1:]
		m.output -= len(next.Output)
		m.mu.Unlock()
		if encoder.Encode(next) != nil {
			return
		}
	}
}

func (m *member) close() {
	m.mu.Lock()
	m.gone = true
	m.mu.Unlock()
	m.ready.Signal()
	_ = m.conn.Close()
}
