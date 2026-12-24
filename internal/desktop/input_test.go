package desktop

import (
	"context"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

// spiedTerminals counts the calls that size a terminal, and lets a test step in
// around one write.
type spiedTerminals struct {
	qroutonv1.TerminalServiceClient

	mu              sync.Mutex
	acquires, sizes int
	writes          int
	before          func(write int)
	answer          func(write int, err error) error
}

func (s *spiedTerminals) AcquireControl(ctx context.Context, req *qroutonv1.AcquireControlRequest, opts ...grpc.CallOption) (*qroutonv1.AcquireControlResponse, error) {
	resp, err := s.TerminalServiceClient.AcquireControl(ctx, req, opts...)
	s.mu.Lock()
	defer s.mu.Unlock()
	if err == nil {
		s.acquires++
	}
	return resp, err
}

func (s *spiedTerminals) Resize(ctx context.Context, req *qroutonv1.ResizeRequest, opts ...grpc.CallOption) (*qroutonv1.ResizeResponse, error) {
	s.mu.Lock()
	s.sizes++
	s.mu.Unlock()
	return s.TerminalServiceClient.Resize(ctx, req, opts...)
}

func (s *spiedTerminals) Write(ctx context.Context, req *qroutonv1.WriteRequest, opts ...grpc.CallOption) (*qroutonv1.WriteResponse, error) {
	s.mu.Lock()
	s.writes++
	n := s.writes
	s.mu.Unlock()
	if s.before != nil {
		s.before(n)
	}
	resp, err := s.TerminalServiceClient.Write(ctx, req, opts...)
	if s.answer != nil {
		err = s.answer(n, err)
	}
	return resp, err
}

func (s *spiedTerminals) counts() (acquires, sizes int) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.acquires, s.sizes
}

// anotherWindow attaches a second window to a's daemon.
func anotherWindow(t *testing.T, a *adapterWorkbench) (*workbenchClient, *fakeRenderer, *spiedTerminals) {
	t.Helper()
	r := newFakeRenderer()
	other, err := attachClient(a.in.Conn, func() {}, "", r.Emit, newLocalClient(r, a.boot, nil), nil)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(other.Close)
	spy := &spiedTerminals{TerminalServiceClient: other.terminals.TerminalServiceClient}
	other.terminals.TerminalServiceClient = spy
	return other, r, spy
}

// drained waits until everything the page sent has had its turn.
func drained(t *testing.T, terminals *terminals, id string) {
	t.Helper()
	waitFor(t, "the input queue to empty", func() bool {
		terminals.mu.Lock()
		defer terminals.mu.Unlock()
		return len(terminals.mounted[id].inputs) == 0
	})
}

// heldTerminal is what the page makes of a control change.
type heldTerminal struct {
	Held       bool
	Cols, Rows int
}

// replyAs answers a program as the page does under the grant this window has.
func replyAs(terminals *terminals, id, text string) error {
	held := terminals.current(id)
	return terminals.reply(id, held.lifetime, fmt.Sprint(held.generation), encoded(text))
}

func toldHeld(t *testing.T, r *fakeRenderer, id string, want heldTerminal) {
	t.Helper()
	waitFor(t, fmt.Sprintf("the page to hear %+v", want), func() bool {
		var told struct {
			Generation string
			Size       struct{ Cols, Rows int }
		}
		return json.Unmarshal(emitted(t, r, terminalControlEvent+id), &told) == nil &&
			heldTerminal{told.Generation != "0", told.Size.Cols, told.Size.Rows} == want
	})
}

func sizeOf(a *adapterWorkbench, id string) (cols, rows int) {
	for _, terminal := range a.kernel.Windows.Terminals(a.slug()) {
		if terminal.ID == id && terminal.Size != nil {
			return terminal.Size.Cols, terminal.Size.Rows
		}
	}
	return 0, 0
}

// Catches a window that redraws or takes an agent somebody else is using by
// being opened, resized, reopened, or answering a program's question.
func TestASecondWindowChangesNeitherSizeNorHolder(t *testing.T) {
	typed := filepath.Join(t.TempDir(), "typed")
	a := newAdapterWorkbench(t, "/bin/sh", "-c", catToMarker, "sh", typed)
	id := a.conversation(t)
	first := &Term{terminals: a.in.terminals}
	if err := first.Start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	other, page, spy := anotherWindow(t, a)
	second := &Term{terminals: other.terminals}
	for _, step := range []error{
		second.Start(id, 100, 30), second.Resize(id, 120, 40), replyAs(other.terminals, id, "answer\n"), second.Start(id, 110, 35),
	} {
		if step != nil {
			t.Fatal(step)
		}
	}
	drained(t, other.terminals, id)
	toldHeld(t, page, id, heldTerminal{Cols: 80, Rows: 24})
	if err := first.Write(id, encoded("mine\n")); err != nil {
		t.Fatal(err)
	}
	markedFile(t, typed, "mine")
	if got, _ := os.ReadFile(typed); string(got) != "mine\n" {
		t.Fatalf("the program was given %q", got)
	}
	if cols, rows := sizeOf(a, id); cols != 80 || rows != 24 || a.in.terminals.current(id).generation == 0 {
		t.Fatalf("a second window left the terminal at %dx%d, held by the first: %v", cols, rows, a.in.terminals.current(id).generation != 0)
	}
	if acquires, sizes := spy.counts(); acquires != 0 || sizes != 0 {
		t.Fatalf("the second window acquired %d times and resized %d", acquires, sizes)
	}

	if err := second.Take(id); err != nil {
		t.Fatal(err)
	}
	toldHeld(t, page, id, heldTerminal{Held: true, Cols: 110, Rows: 35})
	toldHeld(t, a.r, id, heldTerminal{Cols: 110, Rows: 35})
	if cols, rows := sizeOf(a, id); cols != 110 || rows != 35 {
		t.Fatalf("a click left the terminal at %dx%d", cols, rows)
	}
}

// Catches a window that cannot type because another holds the terminal, and
// keys lost, doubled or reordered when it changes hands under them.
func TestTypingTakesTheTerminalInOrder(t *testing.T) {
	const keys = 500
	typed := filepath.Join(t.TempDir(), "typed")
	a := newAdapterWorkbench(t, "/bin/sh", "-c", "stty -icanon; "+catToMarker, "sh", typed)
	id := a.conversation(t)
	first := &Term{terminals: a.in.terminals}
	if err := first.Start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	other, _, spy := anotherWindow(t, a)
	second := &Term{terminals: other.terminals}
	if err := second.Start(id, 100, 30); err != nil {
		t.Fatal(err)
	}
	// The takeover lands after the window has checked that it holds the terminal.
	spy.before = func(write int) {
		if write != keys/2 {
			return
		}
		if err := first.Take(id); err != nil {
			t.Error(err)
		}
		drained(t, a.in.terminals, id)
	}
	var want strings.Builder
	for i := range keys {
		key := fmt.Sprintf("%03d;", i)
		want.WriteString(key)
		if err := second.Write(id, encoded(key)); err != nil {
			t.Fatal(err)
		}
	}
	markedFile(t, typed, fmt.Sprintf("%03d;", keys-1))
	if got, _ := os.ReadFile(typed); string(got) != want.String() {
		t.Fatalf("the program was given %q", got)
	}
	if acquires, sizes := spy.counts(); acquires != 2 || sizes != 0 {
		t.Fatalf("two takeovers acquired %d times and resized %d times more", acquires, sizes)
	}
	if cols, rows := sizeOf(a, id); cols != 100 || rows != 30 {
		t.Fatalf("typing left the terminal at %dx%d", cols, rows)
	}
}

// Catches a key run twice because the reply to its write went missing.
func TestTypingIsNotResentAfterALostReply(t *testing.T) {
	typed := filepath.Join(t.TempDir(), "typed")
	a := newAdapterWorkbench(t, "/bin/sh", "-c", "stty -icanon; "+catToMarker, "sh", typed)
	id := a.conversation(t)
	other, _, spy := anotherWindow(t, a)
	term := &Term{terminals: other.terminals}
	if err := term.Start(id, 100, 30); err != nil {
		t.Fatal(err)
	}
	spy.answer = func(write int, err error) error {
		if write == 1 {
			return status.Error(codes.Unavailable, "the reply was lost")
		}
		return err
	}
	for _, key := range []string{"once;", "after;"} {
		if err := term.Write(id, encoded(key)); err != nil {
			t.Fatal(err)
		}
	}
	markedFile(t, typed, "after;")
	if got, _ := os.ReadFile(typed); string(got) != "once;after;" {
		t.Fatalf("the program was given %q", got)
	}
}

// refusingWrites holds each write until told what to answer.
type refusingWrites struct {
	scriptedDriver
	writing chan string
	answers chan error
}

func (r *refusingWrites) Attach(context.Context, *qroutonv1.AttachRequest, ...grpc.CallOption) (*qroutonv1.AttachResponse, error) {
	return &qroutonv1.AttachResponse{Lifetime: "one"}, nil
}

func (r *refusingWrites) Write(_ context.Context, req *qroutonv1.WriteRequest, _ ...grpc.CallOption) (*qroutonv1.WriteResponse, error) {
	r.writing <- string(req.GetData())
	return &qroutonv1.WriteResponse{}, api.ToStatus(<-r.answers)
}

// Catches input that keeps retrying a terminal it cannot hold, and input meant
// for one daemon typed into the terminal of the same name on the next.
func TestTypingIsDroppedAfterOneResendOrWithItsMount(t *testing.T) {
	driver := &refusingWrites{scriptedDriver: scriptedDriver{acquire: func(int) error { return nil }},
		writing: make(chan string), answers: make(chan error)}
	terminals := newTerminals(driver)
	if err := terminals.start("window-1", 80, 24); err != nil {
		t.Fatal(err)
	}
	for _, key := range []string{"a", "b", "c"} {
		if err := terminals.write("window-1", encoded(key), grantID{}); err != nil {
			t.Fatal(err)
		}
	}
	for _, want := range []string{"a", "a", "b"} {
		if got := <-driver.writing; got != want {
			t.Fatalf("sent %q, want %q", got, want)
		}
		if want == "b" {
			break
		}
		driver.answers <- api.ErrNoControl
	}
	terminals.forget()
	if err := terminals.start("window-1", 80, 24); err != nil {
		t.Fatal(err)
	}
	if err := terminals.write("window-1", encoded("new"), grantID{}); err != nil {
		t.Fatal(err)
	}
	if got := <-driver.writing; got != "new" {
		t.Fatalf("the next daemon's terminal was given %q", got)
	}
	// Both the resend of "b" and "c" would go to the next daemon.
	driver.answers <- api.ErrNoControl
	driver.answers <- api.ErrNoControl
	if got := <-driver.writing; got != "new" {
		t.Fatalf("the next daemon's terminal was given %q", got)
	}
	driver.answers <- nil
	drained(t, terminals, "window-1")
	select {
	case got := <-driver.writing:
		t.Fatalf("the next daemon's terminal was given %q", got)
	case <-time.After(100 * time.Millisecond):
	}
}

// lateGrants is a daemon whose takeovers wait to be let through.
type lateGrants struct {
	refusingWrites
	asked chan struct{}
	let   chan uint64
}

func (l *lateGrants) AcquireControl(_ context.Context, req *qroutonv1.AcquireControlRequest, _ ...grpc.CallOption) (*qroutonv1.AcquireControlResponse, error) {
	if !req.GetTakeover() {
		return nil, api.ToStatus(api.ErrTerminalBusy)
	}
	l.asked <- struct{}{}
	generation := <-l.let
	return &qroutonv1.AcquireControlResponse{Generation: generation, Revision: generation}, nil
}

// Catches an answer made under one grant, or under none, reaching the program
// under the next, where whoever held the terminal between may have answered.
func TestAReplyNeverCrossesATakeover(t *testing.T) {
	const id, life = "window-1", "one"
	daemon := &lateGrants{refusingWrites: refusingWrites{writing: make(chan string), answers: make(chan error)}, asked: make(chan struct{}), let: make(chan uint64)}
	terminals := newTerminals(daemon)
	if err := terminals.start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	send := func(err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
	}
	wrote := func(want string, answer error) {
		t.Helper()
		if got := <-daemon.writing; got != want {
			t.Fatalf("the program was given %q, want %q", got, want)
		}
		daemon.answers <- answer
	}

	// An observer clicks, and its page answers before and after it hears.
	send(terminals.take(id))
	<-daemon.asked
	send(terminals.reply(id, life, "0", encoded("made holding nothing")))
	send(terminals.write(id, encoded("a"), grantID{}))
	send(terminals.reply(id, life, "2", encoded("made under 2")))
	send(terminals.reply(id, "another daemon", "2", encoded("made elsewhere")))
	daemon.let <- 2
	wrote("a", nil)
	wrote("made under 2", nil)

	// The holder loses the terminal with answers waiting behind a key, then
	// types and so takes it back.
	send(terminals.write(id, encoded("b"), grantID{}))
	if got := <-daemon.writing; got != "b" {
		t.Fatalf("the program was given %q", got)
	}
	send(terminals.reply(id, life, "2", encoded("waiting under 2")))
	send(terminals.write(id, encoded("c"), grantID{}))
	terminals.remember(id, life, 0, 3)
	send(terminals.reply(id, life, "2", encoded("late under 2")))
	send(terminals.reply(id, life, "3", encoded("made under another window's 3")))
	terminals.mu.Lock()
	queued := len(terminals.mounted[id].inputs)
	terminals.mu.Unlock()
	if queued != 3 {
		t.Fatalf("%d inputs wait, want two keys and the reply made before the loss", queued)
	}
	daemon.answers <- api.ErrNoControl
	<-daemon.asked
	daemon.let <- 4
	wrote("b", nil)
	wrote("c", nil)
	send(terminals.reply(id, life, "2", encoded("later still under 2")))
	send(terminals.reply(id, life, "4", encoded("made under 4")))
	wrote("made under 4", nil)
	drained(t, terminals, id)
	select {
	case got := <-daemon.writing:
		t.Fatalf("the program was also given %q", got)
	case <-time.After(100 * time.Millisecond):
	}
}
