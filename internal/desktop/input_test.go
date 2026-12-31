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
	other, err := attachClient(a.in.Conn, func() {}, "", r.Emit, newLocalClient(r, a.boot, nil), unlinked())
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

func toldHeld(t *testing.T, r *fakeRenderer, id string, want heldTerminal) {
	t.Helper()
	waitFor(t, fmt.Sprintf("the page to hear %+v", want), func() bool {
		var got heldTerminal
		return json.Unmarshal(emitted(t, r, terminalControlEvent+id), &got) == nil && got == want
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
	t.Parallel()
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
		second.Start(id, 100, 30), second.Resize(id, 120, 40), second.Reply(id, encoded("answer\n")), second.Start(id, 110, 35),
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
	t.Parallel()
	const keys = 500
	typed := filepath.Join(t.TempDir(), "typed")
	a := newAdapterWorkbench(t, "/bin/sh", "-c", "stty -icanon -echo && "+catToMarker, "sh", typed)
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
	// Wait for stty and the redirection before sending the burst of keys.
	markedFile(t, typed, "")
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
		if i == 0 {
			// A window that has yet to hear it lost the terminal has nothing to take.
			toldHeld(t, a.r, id, heldTerminal{Cols: 100, Rows: 30})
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
	t.Parallel()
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
	t.Parallel()
	driver := &refusingWrites{scriptedDriver: scriptedDriver{acquire: func(int) error { return nil }},
		writing: make(chan string), answers: make(chan error)}
	terminals := newTerminals(driver)
	if err := terminals.start("window-1", 80, 24); err != nil {
		t.Fatal(err)
	}
	for _, key := range []string{"a", "b", "c"} {
		if err := terminals.write("window-1", encoded(key), false); err != nil {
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
	if err := terminals.write("window-1", encoded("new"), false); err != nil {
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

// Catches a program's question answered under a later grant, when whoever held
// the terminal between may have answered it already.
func TestAReplyNeverCrossesATakeover(t *testing.T) {
	t.Parallel()
	const id, life = "window-1", "one"
	daemon := &lateGrants{refusingWrites: refusingWrites{writing: make(chan string), answers: make(chan error)}, asked: make(chan struct{}), let: make(chan uint64)}
	terminals := newTerminals(daemon)
	if err := terminals.start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	queue := func(text string, reply bool) {
		t.Helper()
		if err := terminals.write(id, encoded(text), reply); err != nil {
			t.Fatal(err)
		}
	}
	wrote := func(want string) {
		t.Helper()
		if got := <-daemon.writing; got != want {
			t.Fatalf("the program was given %q, want %q", got, want)
		}
	}

	// An observer types, and answers while its takeover is under way.
	queue("a", false)
	<-daemon.asked
	queue("made holding nothing", true)
	queue("b", false)
	daemon.let <- 2
	wrote("a")
	daemon.answers <- nil
	wrote("b")

	// It loses the terminal and has it back with an answer still waiting.
	queue("made under 2", true)
	queue("c", false)
	terminals.remember(id, life, 0, 3)
	queue("made holding nothing again", true)
	terminals.remember(id, life, 4, 4)
	queue("made under 4", true)
	daemon.answers <- nil
	wrote("c")
	daemon.answers <- nil
	wrote("made under 4")
	daemon.answers <- nil
	drained(t, terminals, id)
}
