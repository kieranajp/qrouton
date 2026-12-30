package link

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"math/rand/v2"
	"net"
	"os"
	"slices"
	"sync"
	"time"

	"github.com/kieranajp/qrouton/internal/remote"
	"github.com/kieranajp/qrouton/internal/workbench"
)

var (
	// joinWait is how long a link that nobody holds waits for its starter.
	joinWait = 10 * time.Second
	// quietLimit bounds everything that no person could be holding up.
	quietLimit = 30 * time.Second
	// askingLimit bounds a sign-in that may ask, except while a question waits.
	// ssh is silent too while somebody approves it on a phone or a security key.
	askingLimit = 2 * time.Minute
)

var firstRetry = time.Second

const (
	lastRetry   = 30 * time.Second
	retryGrowth = 1.6
	retryJitter = 0.2

	acceptPause = 100 * time.Millisecond
)

// server is a link. Only its loop touches the fields below do.
type server struct {
	host, build string
	files       workbench.LinkFiles

	do   chan func()
	over chan struct{}
	ends sync.WaitGroup

	state  Event
	shared *remote.Shared
	// wasUp says that a failure is a loss, to be mended without being asked.
	wasUp   bool
	running *attempt
	waiting []*try
	retry   *time.Timer
	delay   time.Duration
	asked   *question
	lastID  uint64
	// ending waits for the lock. leaving has it, and nobody can join.
	ending, forced, leaving bool

	mu      sync.Mutex
	members map[*member]struct{}
}

// try is an attempt a holder wants, or with no member one that nobody asked for.
type try struct {
	member *member
	ask    bool
}

type attempt struct {
	*try
	cancel context.CancelFunc
	// replaced says that its failure no longer counts, even one that came first.
	replaced bool
	// withdrawn says that its holder wants no more of it, and is not to have another.
	withdrawn bool
}

type question struct {
	id     uint64
	member *member
	answer chan string
}

// Serve holds the link to host until its last holder leaves or ctx ends.
func Serve(ctx context.Context, host, build string) error {
	// An ssh that a jump host starts has no BatchMode to stop it asking.
	if err := os.Setenv(askpassRequire, askNever); err != nil {
		return err
	}
	files, err := workbench.NewLinkFiles(Format, host)
	if err != nil {
		return err
	}
	// First, so that of two links racing to start only one touches the rest. A
	// holder is not greeted until all of it is ready.
	status, err := net.Listen("unix", files.Status)
	if err != nil {
		return err
	}
	defer status.Close()
	remote.EndOrphan(ctx, host, files.Control)
	data, err := net.Listen("unix", files.Data)
	if err != nil {
		return err
	}
	defer data.Close()

	s := &server{
		host: host, build: build, files: files,
		do: make(chan func()), over: make(chan struct{}), members: map[*member]struct{}{},
		state: Event{Kind: KindState, State: Stopped, Socket: files.Data},
		retry: time.NewTimer(0), delay: firstRetry,
	}
	s.retry.Stop()
	go accept(status, s.hold)
	go accept(data, s.carry)
	unjoined := time.AfterFunc(joinWait, func() { s.post(s.endIfUnheld) })
	defer unjoined.Stop()
	defer context.AfterFunc(ctx, func() { s.post(func() { s.forced = true; s.end() }) })()

	s.loop()
	_ = status.Close()
	_ = data.Close()
	s.drop()
	for _, m := range s.everyone() {
		m.close()
	}
	close(s.over)
	s.ends.Wait()
	return nil
}

func accept(listener net.Listener, serve func(net.Conn)) {
	for {
		conn, err := listener.Accept()
		if errors.Is(err, net.ErrClosed) {
			return
		}
		if err != nil {
			time.Sleep(acceptPause)
			continue
		}
		go serve(conn)
	}
}

// post runs f on the loop, or not at all once the link is over.
func (s *server) post(f func()) {
	select {
	case s.do <- f:
	case <-s.over:
	}
}

func (s *server) loop() {
	for !s.leaving || s.running != nil {
		select {
		case f := <-s.do:
			f()
		case <-s.retry.C:
			if s.state.State == Retrying && s.running == nil {
				s.start(&try{})
			}
		}
	}
}

// hold serves one holder until it goes, however it does.
func (s *server) hold(conn net.Conn) {
	m := newMember(conn)
	go m.write()
	s.post(func() { s.join(m) })
	for requests := json.NewDecoder(conn); ; {
		var r Request
		if requests.Decode(&r) != nil {
			break
		}
		s.post(func() { s.handle(m, r) })
	}
	m.close()
	s.post(func() { s.part(m) })
}

func (s *server) join(m *member) {
	if s.leaving {
		m.close()
		return
	}
	s.mu.Lock()
	s.members[m] = struct{}{}
	s.mu.Unlock()
	m.send(s.state)
}

func (s *server) part(m *member) {
	s.mu.Lock()
	delete(s.members, m)
	s.mu.Unlock()
	s.withdraw(m)
	s.endIfUnheld()
}

func (s *server) everyone() []*member {
	s.mu.Lock()
	defer s.mu.Unlock()
	all := make([]*member, 0, len(s.members))
	for m := range s.members {
		all = append(all, m)
	}
	return all
}

func (s *server) handle(m *member, r Request) {
	switch r.Verb {
	case Try:
		s.wantAttempt(&try{member: m, ask: r.Ask})
	case Cancel:
		if s.withdraw(m) {
			s.cancelled(m)
		}
	case Answer:
		if s.asked != nil && s.asked.id == r.ID && s.asked.member == m {
			s.asked.answer <- r.Text
			s.asked = nil
		}
	}
}

func (s *server) wantAttempt(t *try) {
	s.withdraw(t.member)
	place := len(s.waiting)
	if t.ask {
		// A try that cannot ask may be refused, which would stop the link first.
		if first := slices.IndexFunc(s.waiting, func(w *try) bool { return !w.ask }); first >= 0 {
			place = first
		}
	}
	s.waiting = slices.Insert(s.waiting, place, t)
	s.limitWait(t)
	if r := s.running; r != nil && (r.member == nil || t.ask && !r.ask) {
		if r.member != nil && !r.replaced && !r.withdrawn {
			again := &try{member: r.member}
			s.waiting = slices.Insert(s.waiting, place+1, again)
			s.limitWait(again)
		}
		r.replaced = true
		r.cancel()
	}
	s.next()
}

func (s *server) limitWait(t *try) {
	time.AfterFunc(quietLimit, func() { s.post(func() { s.giveUp(t) }) })
}

// giveUp ends the wait of a try that is behind a question nobody has answered.
func (s *server) giveUp(t *try) {
	place := slices.Index(s.waiting, t)
	if place < 0 {
		return
	}
	if s.asked == nil {
		s.limitWait(t)
		return
	}
	s.waiting = slices.Delete(s.waiting, place, place+1)
	busy := failure{text: fmt.Sprintf(busyFormat, s.host), own: true}
	s.answer(t.member, busy.event(Stopped))
}

// withdraw ends the attempt that m asked for, which then says so itself. It
// reports whether m only had a place in the queue, and so nothing to say it.
func (s *server) withdraw(m *member) (queued bool) {
	before := len(s.waiting)
	s.waiting = slices.DeleteFunc(s.waiting, func(t *try) bool { return t.member == m })
	if s.running != nil && s.running.member == m {
		s.running.withdrawn = true
		s.running.cancel()
		return false
	}
	return len(s.waiting) < before
}

// cancelled tells m that its attempt is over. A link that has been up goes on
// retrying by itself.
func (s *server) cancelled(m *member) {
	if s.wasUp {
		s.tell(m)
		return
	}
	s.answer(m, Event{State: Stopped})
}

func (s *server) next() {
	if s.running != nil || s.leaving || len(s.waiting) == 0 {
		return
	}
	t := s.waiting[0]
	s.waiting = s.waiting[1:]
	s.start(t)
}

func (s *server) start(t *try) {
	s.retry.Stop()
	ctx, cancel := context.WithCancel(context.Background())
	a := &attempt{try: t, cancel: cancel}
	s.running = a
	if !s.wasUp {
		s.set(Event{State: Connecting})
	}
	shared := s.shared
	go func() {
		shared, build, failed := s.attempt(ctx, t, shared)
		cancelled := ctx.Err() != nil
		cancel()
		s.post(func() { s.finish(a, shared, build, failed, cancelled) })
	}()
}

func (s *server) finish(a *attempt, shared *remote.Shared, build string, failed *failure, cancelled bool) {
	cancelled = cancelled || a.replaced
	if slices.ContainsFunc(s.waiting, func(t *try) bool { return t.member == a.member }) {
		// It has asked again, and is owed only that outcome.
		a.member = nil
	}
	if shared != nil && shared != s.shared {
		go s.watch(shared)
	}
	s.running, s.shared = nil, shared
	if failed == nil {
		s.wasUp, s.delay = true, firstRetry
		s.set(Event{State: Up, Build: build})
		s.tell(a.member)
		for _, t := range s.waiting {
			s.tell(t.member)
		}
		s.waiting = nil
		return
	}
	switch {
	case cancelled && !s.wasUp:
		if !a.replaced || len(s.waiting) == 0 {
			s.drop()
		}
		s.cancelled(a.member)
		if len(s.waiting) == 0 {
			s.set(Event{State: Stopped})
		}
		s.next()
		return
	case cancelled:
		if s.state.State == Retrying {
			s.schedule()
		}
	case s.state.State == Up && failed.reason == "":
		// Such as one session too many, which costs nobody else theirs.
		s.answer(a.member, failed.event(Stopped))
		s.next()
		return
	default:
		s.fail(failed)
	}
	s.tell(a.member)
	s.next()
}

// fail keeps a sign-in that still works, since the daemon may only be restarting.
func (s *server) fail(f *failure) {
	e := f.event(Retrying)
	if s.wasUp && !f.reason.final() {
		s.set(e)
		s.schedule()
		return
	}
	e.State = Stopped
	s.wasUp, s.delay = false, firstRetry
	s.drop()
	s.set(e)
}

func (s *server) schedule() {
	s.retry.Reset(time.Duration(float64(s.delay) * (1 + retryJitter*(2*rand.Float64()-1))))
	s.delay = min(time.Duration(float64(s.delay)*retryGrowth), lastRetry)
}

// watch notices when ssh goes.
func (s *server) watch(shared *remote.Shared) {
	select {
	case <-shared.Done():
	case <-s.over:
		return
	}
	s.post(func() {
		if s.shared != shared {
			return
		}
		s.shared = nil
		if s.state.State == Up {
			s.fail(describe(Lost, shared.Err()))
		}
	})
}

func (s *server) drop() {
	if s.shared != nil {
		_ = s.shared.Close()
		s.shared = nil
	}
}

func (s *server) set(e Event) {
	e.Kind, e.Socket = KindState, s.files.Data
	s.state = e
	for _, m := range s.everyone() {
		m.send(e)
	}
}

// tell gives a holder the state as the outcome of the attempt it asked for.
func (s *server) tell(m *member) { s.answer(m, s.state) }

func (s *server) answer(m *member, e Event) {
	if m != nil {
		e.Kind, e.Socket, e.Tried = KindState, s.files.Data, true
		m.send(e)
	}
}

// Write passes on what ssh prints. It must not wait for the loop, which may be
// waiting for that ssh to end.
func (s *server) Write(p []byte) (int, error) {
	said := slices.Clone(p)
	for _, m := range s.everyone() {
		m.send(Event{Kind: KindOutput, Output: said})
	}
	return len(p), nil
}

// ask puts ssh's question to the holder whose attempt it is, and to nobody else.
func (s *server) ask(m *member) remote.Ask {
	return func(ctx context.Context, text string) (string, bool) {
		q := &question{member: m, answer: make(chan string, 1)}
		s.post(func() {
			s.lastID++
			q.id = s.lastID
			s.asked = q
			m.send(Event{Kind: KindQuestion, ID: q.id, Question: text})
		})
		select {
		case answer := <-q.answer:
			return answer, true
		case <-ctx.Done():
			s.post(func() {
				if s.asked == q {
					s.asked = nil
					m.send(Event{Kind: KindWithdrawn, ID: q.id})
				}
			})
			return "", false
		}
	}
}

func (s *server) endIfUnheld() {
	if len(s.everyone()) == 0 {
		s.end()
	}
}

// end takes the lock before the last look for a holder, so that none can join a
// link that is going.
func (s *server) end() {
	if s.ending {
		return
	}
	s.ending = true
	s.ends.Go(func() {
		var left sync.Once
		_ = s.files.WithLock(context.Background(), func() error { left.Do(s.leave); return nil })
		// A link that cannot have the lock must still go.
		left.Do(s.leave)
	})
}

func (s *server) leave() {
	left := make(chan bool, 1)
	s.post(func() {
		s.ending = false
		if s.leaving = s.forced || len(s.everyone()) == 0; s.leaving && s.running != nil {
			s.running.cancel()
		}
		left <- s.leaving
	})
	select {
	case <-s.over:
	case leaving := <-left:
		if !leaving {
			return
		}
		<-s.over
	}
	_ = os.Remove(s.files.Log)
	s.files.Remove()
}

// carry joins one client to the daemon. While the link is down it closes the
// client at once, so that nothing waits in a buffer.
func (s *server) carry(client net.Conn) {
	defer client.Close()
	up := make(chan *remote.Shared, 1)
	s.post(func() {
		if s.state.State != Up {
			up <- nil
			return
		}
		up <- s.shared
	})
	var shared *remote.Shared
	select {
	case shared = <-up:
	case <-s.over:
	}
	if shared == nil {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), quietLimit)
	defer cancel()
	far, err := shared.Relay(ctx)
	if err != nil {
		s.post(func() { s.relayFailed(shared, err) })
		return
	}
	ended := make(chan struct{}, 2)
	go func() { _, _ = io.Copy(far, client); ended <- struct{}{} }()
	go func() { _, _ = io.Copy(client, far); ended <- struct{}{} }()
	<-ended
	_ = client.Close()
	_ = far.Close()
}

// relayFailed takes the link down only for what every other client would meet too.
func (s *server) relayFailed(shared *remote.Shared, err error) {
	f := describe("", err)
	if s.shared == shared && s.state.State == Up && f.reason != "" {
		s.fail(f)
	}
}
