package desktop

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

// stall waits until the translator is inside the renderer so it cannot
// resubscribe before the test releases it.
func stall(t *testing.T, a *adapterWorkbench) func() {
	t.Helper()
	paused, resume := make(chan struct{}), make(chan struct{})
	r := a.r
	r.mu.Lock()
	draws := r.draws
	r.draws = func(event string, payload any) {
		if event == assemblyRequestedEvent && payload == "stall" {
			close(paused)
			<-resume
			return
		}
		draws(event, payload)
	}
	r.mu.Unlock()
	release := sync.OnceFunc(func() {
		r.mu.Lock()
		r.draws = draws
		r.mu.Unlock()
		close(resume)
	})
	t.Cleanup(release)
	hubOf(a.kernel).AssemblyRequested("stall", nil)
	select {
	case <-paused:
	case <-time.After(waitCeiling):
		t.Fatal("the translator never reached the renderer")
	}
	return release
}

// One event larger than the hub's 32 MiB queue breaks the stream regardless
// of how many smaller events gRPC buffers. Share the string across entries.
func overflow(a *adapterWorkbench) {
	block := strings.Repeat("x", 32<<10)
	orgs := make([]string, 1024)
	for i := range orgs {
		orgs[i] = block
	}
	hubOf(a.kernel).OrgsChanged(orgs)
}

// painted waits for the page's latest data event under name to hold want, as a
// replay when replay is set, and returns it.
func painted(t *testing.T, a *adapterWorkbench, name, want string, replay bool) map[string]any {
	t.Helper()
	var got map[string]any
	waitFor(t, name+" to paint "+want, func() bool {
		got = nil
		_ = json.Unmarshal(emitted(t, a.r, name), &got)
		data, _ := base64.StdEncoding.DecodeString(fmt.Sprint(got["encoded"]))
		return got["replay"] == replay && strings.Contains(string(data), want)
	})
	return got
}

// held waits until the core's own copy of a tab holds want.
func held(t *testing.T, a *adapterWorkbench, id, want string) {
	t.Helper()
	waitFor(t, id+" to hold "+want, func() bool {
		read, err := a.host.Read(context.Background(), id, true)
		return err == nil && strings.Contains(read.Text, want)
	})
}

// Catches output lost in a stream break: a tab flooding a stalled page breaks
// its stream, and what it wrote after that must still reach the page, followed
// by live output. The hub flood makes the break certain where the transport
// would absorb the tab's.
func TestAFloodedTabReplaysItsRingAfterTheResubscribe(t *testing.T) {
	t.Parallel()
	a := newAdapterWorkbench(t)
	windows := &Windows{windows: a.in.windows, terminals: a.in.terminals}
	id := a.shell(t, `read go; seq 1 200000; read go; echo flood-done; exec cat`)
	if err := windows.Start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	release := stall(t, a)
	if err := windows.Write(id, encoded("go\n")); err != nil {
		t.Fatal(err)
	}
	held(t, a, id, "200000")
	overflow(a)
	if err := a.kernel.Windows.Write(id, []byte("go\n")); err != nil {
		t.Fatal(err)
	}
	held(t, a, id, "flood-done")
	release()

	painted(t, a, windowDataEvent+id, "flood-done", true)
	if err := windows.Write(id, encoded("live-after\n")); err != nil {
		t.Fatal(err)
	}
	painted(t, a, windowDataEvent+id, "live-after", false)
}

// Catches a tab stuck open: its exit during a stream break must still end it
// on the page once the stream is back.
func TestATabThatExitsInAStreamBreakEndsAfterTheResubscribe(t *testing.T) {
	t.Parallel()
	a := newAdapterWorkbench(t)
	windows := &Windows{windows: a.in.windows, terminals: a.in.terminals}
	id := a.shell(t, `read go; echo exiting; exit 3`)
	if err := windows.Start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	release := stall(t, a)
	overflow(a)
	if err := a.kernel.Windows.Write(id, []byte("go\n")); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the tab to exit", func() bool {
		read, err := a.host.Read(context.Background(), id, false)
		return err == nil && read.Terminal != nil && read.Terminal.ExitCode != nil
	})
	release()

	if got := painted(t, a, windowDataEvent+id, "exiting", true); got["exit_code"] != float64(3) {
		t.Fatalf("the replay carried exit_code %v, want 3", got["exit_code"])
	}
}

// Catches a silent drop: a replay to a client with no live stream reaches
// nobody, so the attach must say so rather than succeed.
func TestAttachWithNoLiveSubscriberFailsFailedPrecondition(t *testing.T) {
	t.Parallel()
	a := newAdapterWorkbench(t)
	id := a.conversation(t)
	if err := (&Term{terminals: a.in.terminals}).Start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	resp, err := qroutonv1.NewWorkbenchServiceClient(a.in.Conn).Hello(context.Background(),
		&qroutonv1.HelloRequest{Protocol: api.ProtocolVersion, ClientName: "unsubscribed"})
	if err != nil {
		t.Fatal(err)
	}
	unsubscribed := qroutonv1.NewTerminalServiceClient(api.Identified(a.in.Conn, resp.GetClientId()))
	_, err = unsubscribed.Attach(context.Background(), &qroutonv1.AttachRequest{TerminalId: id})
	if status.Code(err) != codes.FailedPrecondition {
		t.Fatalf("an attach with no live stream = %v, want FailedPrecondition", err)
	}
}

// Catches a page mount during a stream break that fails, or that never
// paints: the mount must succeed and the terminal paint once the stream is back.
func TestATermStartInAStreamBreakPaintsAfterTheResubscribe(t *testing.T) {
	t.Parallel()
	a := newAdapterWorkbench(t, "/bin/sh", "-c", `printf 'scrollback-marker\n'; exec cat`)
	id := a.conversation(t)
	term := &Term{terminals: a.in.terminals}
	if err := term.Start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	painted(t, a, ptyDataEvent+id, "scrollback-marker", false)
	release := stall(t, a)
	overflow(a)
	if err := term.Start(id, 100, 30); err != nil {
		t.Fatalf("a Start during a stream break = %v, want nil", err)
	}
	release()

	painted(t, a, ptyDataEvent+id, "scrollback-marker", true)
}

// pausedAttach holds the first attach made once armed until released.
type pausedAttach struct {
	qroutonv1.TerminalServiceClient

	armed    atomic.Bool
	inflight chan struct{}
	release  chan struct{}
}

func (p *pausedAttach) Attach(ctx context.Context, req *qroutonv1.AttachRequest, opts ...grpc.CallOption) (*qroutonv1.AttachResponse, error) {
	if p.armed.CompareAndSwap(true, false) {
		close(p.inflight)
		<-p.release
	}
	return p.TerminalServiceClient.Attach(ctx, req, opts...)
}

// Catches a re-attach that undoes a resize made while it was paused: the page
// resizes after the stream is back but before the re-attach's replay lands,
// and the terminal must keep that newer size.
func TestAReattachDoesNotUndoAResizeMadeBeforeItsReplay(t *testing.T) {
	t.Parallel()
	marker := filepath.Join(t.TempDir(), "size")
	a := newAdapterWorkbench(t, "/bin/sh", "-c", `printf 'resize-marker\n'; `+sizeToMarker, "sh", marker)
	gate := &pausedAttach{TerminalServiceClient: a.in.terminals.TerminalServiceClient, inflight: make(chan struct{}), release: make(chan struct{})}
	a.in.terminals.TerminalServiceClient = gate
	id := a.conversation(t)
	term := &Term{terminals: a.in.terminals}
	if err := term.Start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	release := stall(t, a)
	overflow(a)
	if err := term.Start(id, 100, 30); err != nil {
		t.Fatal(err)
	}
	gate.armed.Store(true)
	release()
	select {
	case <-gate.inflight:
	case <-time.After(5 * time.Second):
		t.Fatal("the re-attach never reached its attach")
	}
	resized := make(chan error, 1)
	go func() { resized <- term.Resize(id, 132, 50) }()
	waitFor(t, "the newer size to be kept", func() bool {
		size, _, _ := a.in.terminals.wanted(a.in.terminals.mounting(id))
		return size.GetCols() == 132
	})
	close(gate.release)
	if err := <-resized; err != nil {
		t.Fatal(err)
	}
	markedFile(t, marker, "50 132")

	painted(t, a, ptyDataEvent+id, "resize-marker", true)
	time.Sleep(200 * time.Millisecond)
	markedFile(t, marker, "50 132")
}

// firstMount waits for the page's replay of an agent tab the page mounts after
// a stream break, and reports whether it came marked first.
func firstMount(t *testing.T, a *adapterWorkbench, id string) bool {
	t.Helper()
	return painted(t, a, windowDataEvent+id, "agent-tab", true)["first"] == true
}

// passMount waits until the page has taken a hub event published now, which
// reaches it behind every replay queued before, so the tab's latest replay is
// the last one either attach produced.
func passMount(t *testing.T, a *adapterWorkbench) {
	t.Helper()
	mark := fmt.Sprintf("after-mount-%d", time.Now().UnixNano())
	hubOf(a.kernel).AssemblyRequested(mark, nil)
	waitFor(t, "the page to pass the mount", func() bool {
		a.r.mu.Lock()
		defer a.r.mu.Unlock()
		return a.r.events[assemblyRequestedEvent] == mark
	})
}

// Catches a re-attach that consumes an unmounted tab's first mount: the page
// would then swallow the terminal queries in that tab's replay, and a program
// waiting on a reply would hang.
func TestAReattachLeavesATabThePageNeverMountedFirst(t *testing.T) {
	t.Parallel()
	a := newAdapterWorkbench(t, "/bin/sh", "-c", `printf 'reattached\n'; exec cat`)
	windows := &Windows{windows: a.in.windows, terminals: a.in.terminals}
	conversation := a.conversation(t)
	if err := (&Term{terminals: a.in.terminals}).Start(conversation, 80, 24); err != nil {
		t.Fatal(err)
	}
	painted(t, a, ptyDataEvent+conversation, "reattached", false)
	tab := a.terminal(t, `printf 'agent-tab\n'; exec cat`)
	held(t, a, tab, "agent-tab")
	release := stall(t, a)
	overflow(a)
	release()
	painted(t, a, ptyDataEvent+conversation, "reattached", true)

	if err := windows.Start(tab, 80, 24); err != nil {
		t.Fatal(err)
	}
	passMount(t, a)
	if !firstMount(t, a, tab) {
		t.Fatal("the page's first mount of the tab replayed without first")
	}
}

// Catches a replay that reached no stream counting as the tab's first mount:
// the mount during the break must still paint as first once the stream is back.
func TestAMountInAStreamBreakStaysFirstAfterTheResubscribe(t *testing.T) {
	t.Parallel()
	a := newAdapterWorkbench(t)
	windows := &Windows{windows: a.in.windows, terminals: a.in.terminals}
	tab := a.terminal(t, `printf 'agent-tab\n'; exec cat`)
	held(t, a, tab, "agent-tab")
	release := stall(t, a)
	overflow(a)
	if err := windows.Start(tab, 80, 24); err != nil {
		t.Fatal(err)
	}
	release()

	// The re-attach replays the tab as an observer before it drives it.
	waitFor(t, "the re-attach to replay the tab marked first", func() bool { return firstMount(t, a, tab) })
}

type listedTerminals struct {
	qroutonv1.WindowServiceClient
	terminals []*qroutonv1.SessionTerminal
}

func (l listedTerminals) ListTerminals(context.Context, *qroutonv1.ListTerminalsRequest, ...grpc.CallOption) (*qroutonv1.ListTerminalsResponse, error) {
	return &qroutonv1.ListTerminalsResponse{Terminals: l.terminals}, nil
}

type goneTerminals struct {
	qroutonv1.TerminalServiceClient
}

func (goneTerminals) Attach(context.Context, *qroutonv1.AttachRequest, ...grpc.CallOption) (*qroutonv1.AttachResponse, error) {
	return nil, status.Error(codes.NotFound, "gone")
}

// Catches a terminal that ended between the listing and its re-attach staying
// open on the page.
func TestAReattachThatFindsNoTerminalEndsIt(t *testing.T) {
	t.Parallel()
	size := &qroutonv1.TerminalSize{Cols: 80, Rows: 24}
	var mu sync.Mutex
	got := map[string]any{}
	tr := &translator{
		windows: listedTerminals{terminals: []*qroutonv1.SessionTerminal{
			{TerminalId: "term-1", Kind: qroutonv1.TerminalKind_TERMINAL_KIND_CONVERSATION, Size: size},
			{TerminalId: "window-2", Kind: qroutonv1.TerminalKind_TERMINAL_KIND_TAB, Size: size},
		}},
		terminals: newTerminals(goneTerminals{}),
		emit: func(event string, payload any) {
			mu.Lock()
			defer mu.Unlock()
			got[event] = payload
		},
	}
	tr.terminals.mount("term-1", nil)
	tr.terminals.mount("window-2", nil)
	tr.reattach(context.Background())
	for _, name := range []string{ptyExitEvent + "term-1", windowExitEvent + "window-2"} {
		if got[name] != -1 {
			t.Fatalf("%s = %v, want -1 in %v", name, got[name], got)
		}
	}
}

// gatedTerminals answers the first attach as a client with no live stream,
// but only once the test lets it, and takes every later attach.
type gatedTerminals struct {
	qroutonv1.TerminalServiceClient

	mu       sync.Mutex
	calls    int
	inflight chan struct{}
	release  chan struct{}
	attached []*qroutonv1.AttachRequest
}

func (g *gatedTerminals) Attach(_ context.Context, req *qroutonv1.AttachRequest, _ ...grpc.CallOption) (*qroutonv1.AttachResponse, error) {
	g.mu.Lock()
	g.calls++
	first := g.calls == 1
	if !first {
		g.attached = append(g.attached, req)
	}
	g.mu.Unlock()
	if first {
		close(g.inflight)
		<-g.release
		return nil, api.ToStatus(api.ErrNoSubscriber)
	}
	return &qroutonv1.AttachResponse{}, nil
}

func (g *gatedTerminals) AcquireControl(context.Context, *qroutonv1.AcquireControlRequest, ...grpc.CallOption) (*qroutonv1.AcquireControlResponse, error) {
	return &qroutonv1.AcquireControlResponse{Generation: 1, Revision: 1}, nil
}

// Catches a mount recorded only after its attach returns: a re-attach running
// while Start's attach is in flight would skip the terminal, and nothing would
// paint it once Start reported NoSubscriber.
func TestAReattachDuringAStartsAttachStillMountsIt(t *testing.T) {
	t.Parallel()
	size := &qroutonv1.TerminalSize{Cols: 80, Rows: 24}
	gate := &gatedTerminals{inflight: make(chan struct{}), release: make(chan struct{})}
	terminals := newTerminals(gate)
	tr := &translator{
		windows: listedTerminals{terminals: []*qroutonv1.SessionTerminal{
			{TerminalId: "window-1", Kind: qroutonv1.TerminalKind_TERMINAL_KIND_TAB, Size: size},
		}},
		terminals: terminals,
		emit:      func(string, any) {},
	}
	started := make(chan error, 1)
	go func() { started <- terminals.start("window-1", 100, 30) }()
	<-gate.inflight
	reattached := make(chan struct{})
	go func() {
		defer close(reattached)
		tr.reattach(context.Background())
	}()
	close(gate.release)
	if err := <-started; err != nil {
		t.Fatalf("a Start with no live stream = %v, want nil", err)
	}
	<-reattached

	gate.mu.Lock()
	defer gate.mu.Unlock()
	if len(gate.attached) != 1 {
		t.Fatalf("the re-attach attached %d times, want 1", len(gate.attached))
	}
	if got := gate.attached[0].FromOffset; got != nil {
		t.Fatalf("the re-attach carried offset %v, want none", got)
	}
}

// scriptedListing answers each listing from a function, which may mount
// terminals after it has taken its snapshot.
type scriptedListing struct {
	qroutonv1.WindowServiceClient
	list func() []*qroutonv1.SessionTerminal
}

func (s scriptedListing) ListTerminals(context.Context, *qroutonv1.ListTerminalsRequest, ...grpc.CallOption) (*qroutonv1.ListTerminalsResponse, error) {
	return &qroutonv1.ListTerminalsResponse{Terminals: s.list()}, nil
}

type recordingTerminals struct {
	qroutonv1.TerminalServiceClient

	mu       sync.Mutex
	attached []string
}

func (r *recordingTerminals) Attach(_ context.Context, req *qroutonv1.AttachRequest, _ ...grpc.CallOption) (*qroutonv1.AttachResponse, error) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.attached = append(r.attached, req.GetTerminalId())
	return &qroutonv1.AttachResponse{}, nil
}

func (*recordingTerminals) AcquireControl(context.Context, *qroutonv1.AcquireControlRequest, ...grpc.CallOption) (*qroutonv1.AcquireControlResponse, error) {
	return &qroutonv1.AcquireControlResponse{Generation: 1, Revision: 1}, nil
}

func listedTab(id string) *qroutonv1.SessionTerminal {
	return &qroutonv1.SessionTerminal{TerminalId: id, Kind: qroutonv1.TerminalKind_TERMINAL_KIND_TAB, Size: &qroutonv1.TerminalSize{Cols: 80, Rows: 24}}
}

// Catches a prune that treats a terminal missing from a stale listing as
// closed: B, mounted after listing {A}, would never be re-attached again.
func TestAReattachKeepsAMountNewerThanItsListing(t *testing.T) {
	t.Parallel()
	rec := &recordingTerminals{}
	terminals := newTerminals(rec)
	terminals.mount("A", nil)
	stale := true
	tr := &translator{
		windows: scriptedListing{list: func() []*qroutonv1.SessionTerminal {
			if stale {
				stale = false
				listing := []*qroutonv1.SessionTerminal{listedTab("A")}
				terminals.mount("B", nil)
				return listing
			}
			return []*qroutonv1.SessionTerminal{listedTab("A"), listedTab("B")}
		}},
		terminals: terminals,
		emit:      func(string, any) {},
	}
	tr.reattach(context.Background())
	rec.mu.Lock()
	rec.attached = nil
	rec.mu.Unlock()
	tr.reattach(context.Background())

	rec.mu.Lock()
	defer rec.mu.Unlock()
	if got := strings.Join(rec.attached, ","); got != "A,B" && got != "B,A" {
		t.Fatalf("the second re-attach attached %q, want A and B", got)
	}
}

// Catches mount tracking read outside its lock: the map a re-attach iterates
// must not be the one a page Start or a failed Start writes.
func TestAReattachReadsNoMountTrackingWhileThePageMounts(t *testing.T) {
	t.Parallel()
	var listing []*qroutonv1.SessionTerminal
	for i := 0; i < 20; i++ {
		listing = append(listing, listedTab(fmt.Sprintf("window-%d", i)))
	}
	terminals := newTerminals(&recordingTerminals{})
	tr := &translator{
		windows:   scriptedListing{list: func() []*qroutonv1.SessionTerminal { return listing }},
		terminals: terminals,
		emit:      func(string, any) {},
	}
	for _, terminal := range listing {
		terminals.mount(terminal.GetTerminalId(), nil)
	}
	done := make(chan struct{})
	var wg sync.WaitGroup
	for w := 0; w < 4; w++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for i := 0; ; i++ {
				select {
				case <-done:
					return
				default:
				}
				id := listing[i%len(listing)].GetTerminalId()
				terminals.mount(id, nil)
				terminals.unmount(id)
			}
		}()
	}
	for i := 0; i < 200; i++ {
		tr.reattach(context.Background())
	}
	close(done)
	wg.Wait()
}

func TestResubscribeRenewsAnExpiredIDForExistingAdapters(t *testing.T) {
	t.Parallel()
	a := newAdapterWorkbench(t)
	reg := &registration{
		workbench: qroutonv1.NewWorkbenchServiceClient(a.in.Conn),
		request:   &qroutonv1.HelloRequest{Protocol: api.ProtocolVersion, ClientName: "viewer"},
	}
	conn := api.IdentifiedBy(a.in.Conn, reg.id)
	windows := qroutonv1.NewWindowServiceClient(conn)
	tr := &translator{reg: reg, events: qroutonv1.NewEventServiceClient(conn)}
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	for _, changed := range []bool{true, false} {
		instance := reg.current.Load().GetInstanceId()
		if changed {
			instance = "previous"
		}
		reg.current.Store(&qroutonv1.HelloResponse{ClientId: "expired", InstanceId: instance})
		tr.after = ^uint64(0)
		if _, err := tr.subscribe(ctx); err != nil {
			t.Fatal(err)
		}
		if reg.id() == "expired" || (tr.after != ^uint64(0)) != changed {
			t.Fatalf("changed instance = %t, resumed with client %q at %d", changed, reg.id(), tr.after)
		}
		if _, err := windows.ListTerminals(ctx, &qroutonv1.ListTerminalsRequest{}); err != nil {
			t.Fatalf("existing adapter still refused: %v", err)
		}
	}
}

// A reload while another client drives the conversation may only watch, and so
// may the terminal's own replies. Fixed sends are input, so each button takes
// the conversation, though the page only hands over a window id.
func TestTakeoverFencesTheDesktopAndItsDocumentButtons(t *testing.T) {
	t.Parallel()
	typed := filepath.Join(t.TempDir(), "typed")
	a := newAdapterWorkbench(t, "/bin/sh", "-c", catToMarker, "sh", typed)
	page := a.pageWindows(t)
	id := a.conversation(t)
	term := &Term{terminals: a.in.terminals}
	if err := term.Start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	buttons := map[string]func(string) error{
		"thoughts/shared/specs/S1-retry.md":   page.SendSpecAnswers,
		"thoughts/shared/audits/A1-tells.md":  page.SendAuditTriage,
		"thoughts/shared/todos/T1-rollout.md": page.SendTodoUpdate,
	}
	docs := map[string]string{}
	for name, send := range buttons {
		docs[name] = a.document(t, name, "# Notes")
		if err := send(docs[name]); err != nil {
			t.Fatalf("%s: %v", name, err)
		}
	}
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	hello, err := qroutonv1.NewWorkbenchServiceClient(a.in.Conn).Hello(ctx, &qroutonv1.HelloRequest{Protocol: api.ProtocolVersion, ClientName: "other"})
	if err != nil {
		t.Fatal(err)
	}
	conn := api.Identified(a.in.Conn, hello.GetClientId())
	events, err := qroutonv1.NewEventServiceClient(conn).Subscribe(ctx, &qroutonv1.SubscribeRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := events.Header(); err != nil {
		t.Fatal(err)
	}
	other := qroutonv1.NewTerminalServiceClient(conn)
	attached, err := other.Attach(ctx, &qroutonv1.AttachRequest{TerminalId: id})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := other.AcquireControl(ctx, &qroutonv1.AcquireControlRequest{TerminalId: id, Lifetime: attached.GetLifetime(), Size: terminalSize(60, 20), Takeover: true}); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "loss of control", func() bool { return a.in.terminals.current(id).generation == 0 })
	if err := term.Start(id, 100, 30); err != nil {
		t.Fatal(err)
	}
	if err := term.Reply(id, encoded("from an observer")); err != nil {
		t.Fatal(err)
	}
	drained(t, a.in.terminals, id)
	if size := a.kernel.Windows.Terminals(a.slug())[0].Size; size == nil || size.Cols != 60 || size.Rows != 20 {
		t.Fatalf("observer resized to %v", size)
	}
	for name, send := range buttons {
		if _, err := other.AcquireControl(ctx, &qroutonv1.AcquireControlRequest{TerminalId: id, Lifetime: attached.GetLifetime(), Size: terminalSize(60, 20), Takeover: true}); err != nil {
			t.Fatal(err)
		}
		waitFor(t, "loss of control", func() bool { return a.in.terminals.current(id).generation == 0 })
		if err := send(docs[name]); err != nil {
			t.Fatalf("%s as observer: %v", name, err)
		}
		if size := a.kernel.Windows.Terminals(a.slug())[0].Size; size.Cols != 100 || size.Rows != 30 {
			t.Fatalf("%s took the conversation at %v, want this window's size", name, size)
		}
	}
	markedFile(t, typed, "todo")
	if got, _ := os.ReadFile(typed); strings.Contains(string(got), "from an observer") {
		t.Fatalf("an observer's reply reached the program: %q", got)
	}
}

func TestAReopenedDesktopCanDriveImmediatelyAfterANormalQuit(t *testing.T) {
	t.Parallel()
	const child = "stty -echo; echo ready; read one; echo first:$one; read two; echo second:$two; exec cat"
	a := newAdapterWorkbench(t, "/bin/sh", "-c", child)
	terms := map[string]string{a.conversation(t): ptyDataEvent, a.shell(t, child): windowDataEvent}
	r := newFakeRenderer()
	other, err := attachClient(a.in.Conn, func() {}, "", r.Emit, newLocalClient(r, a.boot, nil), unlinked())
	if err != nil {
		t.Fatal(err)
	}
	defer other.Close()
	first := &adapterWorkbench{r: r}
	for id, event := range terms {
		if err := other.terminals.start(id, 80, 24); err != nil {
			t.Fatal(err)
		}
		painted(t, first, event+id, "ready", false)
		if err := other.terminals.write(id, encoded("before\n"), false); err != nil {
			t.Fatal(err)
		}
		painted(t, first, event+id, "first:before", false)
	}
	other.Close()
	for id, event := range terms {
		if err := a.in.terminals.start(id, 80, 24); err != nil {
			t.Fatal(err)
		}
		painted(t, a, event+id, "first:before", true)
		if err := a.in.terminals.write(id, encoded("after\n"), false); err != nil {
			t.Fatal(err)
		}
		painted(t, a, event+id, "second:after", false)
	}
}

// scriptedDriver answers each acquire from a function and records every size
// the core is sent.
type scriptedDriver struct {
	recordingTerminals
	acquire func(call int) error
	calls   int
	sizes   []int32
}

func (s *scriptedDriver) size(req interface {
	GetSize() *qroutonv1.TerminalSize
}) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.sizes = append(s.sizes, req.GetSize().GetCols())
}

func (s *scriptedDriver) sent() []int32 {
	s.mu.Lock()
	defer s.mu.Unlock()
	return append([]int32(nil), s.sizes...)
}

func (s *scriptedDriver) AcquireControl(_ context.Context, req *qroutonv1.AcquireControlRequest, _ ...grpc.CallOption) (*qroutonv1.AcquireControlResponse, error) {
	s.calls++
	if err := s.acquire(s.calls); err != nil {
		return nil, api.ToStatus(err)
	}
	s.size(req)
	return &qroutonv1.AcquireControlResponse{Generation: 1, Revision: 1}, nil
}

func (s *scriptedDriver) Resize(_ context.Context, req *qroutonv1.ResizeRequest, _ ...grpc.CallOption) (*qroutonv1.ResizeResponse, error) {
	s.size(req)
	return &qroutonv1.ResizeResponse{}, nil
}

// Catches a resize dropped because the mount was still acquiring, which would
// leave the terminal at the size the page has already left.
func TestAResizeDuringAnAcquireIsTheLastSizeSent(t *testing.T) {
	t.Parallel()
	inflight, release := make(chan struct{}), make(chan struct{})
	driver := &scriptedDriver{acquire: func(int) error {
		close(inflight)
		<-release
		return nil
	}}
	terminals := newTerminals(driver)
	started, resized := make(chan error, 1), make(chan error, 1)
	go func() { started <- terminals.start("window-1", 80, 24) }()
	<-inflight
	go func() { resized <- terminals.resize("window-1", 120, 40) }()
	waitFor(t, "the newer size to be kept", func() bool {
		size, _, _ := terminals.wanted(terminals.mounting("window-1"))
		return size.GetCols() == 120
	})
	close(release)
	if err := errors.Join(<-started, <-resized); err != nil {
		t.Fatal(err)
	}
	if sent := driver.sent(); len(sent) == 0 || sent[len(sent)-1] != 120 {
		t.Fatalf("the core was sent widths %v, want 120 last", sent)
	}
}

// Catches an observer's resizes forgotten, so the terminal it later regains
// takes a size its page no longer has.
func TestARegainedTerminalTakesTheNewestSize(t *testing.T) {
	t.Parallel()
	driver := &scriptedDriver{acquire: func(call int) error {
		if call == 1 {
			return api.ErrTerminalBusy
		}
		return nil
	}}
	terminals := newTerminals(driver)
	if err := terminals.start("window-1", 80, 24); err != nil {
		t.Fatal(err)
	}
	if err := terminals.resize("window-1", 120, 40); err != nil {
		t.Fatal(err)
	}
	if sent := driver.sent(); len(sent) != 0 {
		t.Fatalf("an observer sent widths %v", sent)
	}
	for range 2 {
		if err := terminals.regain(t.Context(), "window-1", ""); err != nil {
			t.Fatal(err)
		}
	}
	if sent := driver.sent(); len(sent) != 1 || sent[0] != 120 || driver.calls != 2 {
		t.Fatalf("regaining sent widths %v over %d acquires, want 120 once", sent, driver.calls)
	}
}

// Catches a tab left unstarted because its stream was replaced between the
// attach and the acquire.
func TestAReattachStartsWhatAReplacedStreamLeftUnstarted(t *testing.T) {
	t.Parallel()
	driver := &scriptedDriver{acquire: func(call int) error {
		if call == 1 {
			return api.ErrNoControl
		}
		return nil
	}}
	terminals := newTerminals(driver)
	tab := listedTab("window-1")
	tab.Size = nil
	tr := &translator{terminals: terminals, emit: func(string, any) {},
		windows: listedTerminals{terminals: []*qroutonv1.SessionTerminal{tab}}}
	if err := terminals.start("window-1", 80, 24); err != nil {
		t.Fatalf("a Start whose stream was replaced = %v, want nil", err)
	}
	tr.reattach(t.Context())
	if sent := driver.sent(); len(sent) != 1 || sent[0] != 80 || terminals.current("window-1").generation == 0 {
		t.Fatalf("the re-attach sent widths %v and holds generation %d", sent, terminals.current("window-1").generation)
	}
}

// Catches a window that only ever watches its own conversation again once
// another client has driven it and gone.
func TestTheDesktopDrivesAgainWhenAnotherClientLetsGo(t *testing.T) {
	t.Parallel()
	for _, leave := range []string{"release", "detach"} {
		t.Run(leave, func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.conversation(t)
			term := &Term{terminals: a.in.terminals}
			if err := term.Start(id, 80, 24); err != nil {
				t.Fatal(err)
			}
			hello, err := qroutonv1.NewWorkbenchServiceClient(a.in.Conn).Hello(t.Context(), &qroutonv1.HelloRequest{Protocol: api.ProtocolVersion})
			if err != nil {
				t.Fatal(err)
			}
			conn := api.Identified(a.in.Conn, hello.GetClientId())
			events, err := qroutonv1.NewEventServiceClient(conn).Subscribe(t.Context(), &qroutonv1.SubscribeRequest{})
			if err != nil {
				t.Fatal(err)
			}
			if _, err := events.Header(); err != nil {
				t.Fatal(err)
			}
			other := qroutonv1.NewTerminalServiceClient(conn)
			attached, err := other.Attach(t.Context(), &qroutonv1.AttachRequest{TerminalId: id})
			if err != nil {
				t.Fatal(err)
			}
			taken, err := other.AcquireControl(t.Context(), &qroutonv1.AcquireControlRequest{TerminalId: id, Lifetime: attached.GetLifetime(), Size: terminalSize(60, 20), Takeover: true})
			if err != nil {
				t.Fatal(err)
			}
			waitFor(t, "loss of control", func() bool { return a.in.terminals.current(id).generation == 0 })
			if err := term.Resize(id, 100, 30); err != nil {
				t.Fatal(err)
			}
			if leave == "release" {
				_, err = other.ReleaseControl(t.Context(), &qroutonv1.ReleaseControlRequest{TerminalId: id, Lifetime: attached.GetLifetime(), Generation: taken.GetGeneration()})
			} else {
				_, err = other.Detach(t.Context(), &qroutonv1.DetachRequest{TerminalId: id, Lifetime: attached.GetLifetime()})
			}
			if err != nil {
				t.Fatal(err)
			}
			waitFor(t, "control to come back", func() bool { return a.in.terminals.current(id).generation != 0 })
			if size := a.kernel.Windows.Terminals(a.slug())[0].Size; size == nil || size.Cols != 100 {
				t.Fatalf("the regained conversation is sized %v, want the page's 100 columns", size)
			}
			if err := term.Write(id, encoded("back\n")); err != nil {
				t.Fatalf("typing after regaining control = %v", err)
			}
		})
	}
}

// Catches another client's look at a tab using up its first mount, after which
// the page swallows the queries its program is waiting on.
func TestAnObserverLeavesATabsFirstMountToItsDriver(t *testing.T) {
	t.Parallel()
	a := newAdapterWorkbench(t)
	tab := a.terminal(t, `printf 'agent-tab\n'; exec cat`)
	held(t, a, tab, "agent-tab")
	hello, err := qroutonv1.NewWorkbenchServiceClient(a.in.Conn).Hello(t.Context(), &qroutonv1.HelloRequest{Protocol: api.ProtocolVersion})
	if err != nil {
		t.Fatal(err)
	}
	conn := api.Identified(a.in.Conn, hello.GetClientId())
	events, err := qroutonv1.NewEventServiceClient(conn).Subscribe(t.Context(), &qroutonv1.SubscribeRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := events.Header(); err != nil {
		t.Fatal(err)
	}
	if _, err := qroutonv1.NewTerminalServiceClient(conn).Attach(t.Context(), &qroutonv1.AttachRequest{TerminalId: tab}); err != nil {
		t.Fatal(err)
	}
	windows := &Windows{windows: a.in.windows, terminals: a.in.terminals}
	if err := windows.Start(tab, 80, 24); err != nil {
		t.Fatal(err)
	}
	passMount(t, a)
	if !firstMount(t, a, tab) {
		t.Fatal("the page's mount was not the first")
	}
	if replay := painted(t, a, windowDataEvent+tab, "agent-tab", true); replay["reset"] != true {
		t.Fatalf("the driver's replay rewound its offset without a reset: %v", replay)
	}
	if err := windows.Start(tab, 80, 24); err != nil {
		t.Fatal(err)
	}
	passMount(t, a)
	if firstMount(t, a, tab) {
		t.Fatal("a second mount was marked first")
	}
}

// Catches a translator or an Ack binding that loses the page's progress: a flood
// far past the window must reach its last line and exit, with every byte
// accounted for or its loss marked.
func TestAFloodThroughTheTranslatorEndsOnItsLastLine(t *testing.T) {
	t.Parallel()
	a := newAdapterWorkbench(t)
	windows := &Windows{windows: a.in.windows, terminals: a.in.terminals}
	id := a.shell(t, `read go; seq 1 300000; read go; exit 7`)
	var next uint64
	var gap string
	const lastLine = "\n300000\r\n"
	var tail string
	var sawLastLine bool
	a.r.mu.Lock()
	draw := a.r.draws
	a.r.draws = func(event string, payload any) {
		if event == windowDataEvent+id {
			var chunk struct {
				Encoded       []byte
				Offset        uint64 `json:",string"`
				Replay, Reset bool
			}
			_ = json.Unmarshal(payload.(json.RawMessage), &chunk)
			a.r.mu.Lock()
			if !chunk.Replay && chunk.Reset != (chunk.Offset != next) {
				gap = fmt.Sprintf("output went from %d to %d, reset %v", next, chunk.Offset, chunk.Reset)
			}
			if chunk.Replay || chunk.Reset {
				tail = ""
			}
			if !chunk.Replay {
				tail += string(chunk.Encoded)
				sawLastLine = sawLastLine || strings.Contains(tail, lastLine)
				if len(tail) >= len(lastLine) {
					tail = tail[len(tail)-len(lastLine)+1:]
				}
			}
			next = chunk.Offset + uint64(len(chunk.Encoded))
			a.r.mu.Unlock()
		}
		draw(event, payload)
	}
	a.r.mu.Unlock()
	if err := windows.Start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	if err := windows.Write(id, encoded("go\n")); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the last line to paint", func() bool {
		a.r.mu.Lock()
		defer a.r.mu.Unlock()
		return sawLastLine
	})
	if err := windows.Write(id, encoded("go\n")); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the exit", func() bool {
		a.r.mu.Lock()
		defer a.r.mu.Unlock()
		return a.r.events[windowExitEvent+id] == 7
	})
	a.r.mu.Lock()
	defer a.r.mu.Unlock()
	if gap != "" {
		t.Fatal(gap)
	}
}

// Catches a desktop that attaches without promising to ack, or a daemon that
// takes sending for drawing: a page that draws nothing must not be sent a flood.
func TestAPageThatDrawsNothingIsSentNoMoreThanAWindow(t *testing.T) {
	t.Parallel()
	a := newAdapterWorkbench(t)
	windows := &Windows{windows: a.in.windows, terminals: a.in.terminals}
	id := a.shell(t, `read go; seq 1 300000; exec cat`)
	var sent int
	a.r.mu.Lock()
	a.r.draws = func(event string, payload any) {
		if event == windowDataEvent+id {
			var chunk struct{ Encoded []byte }
			_ = json.Unmarshal(payload.(json.RawMessage), &chunk)
			a.r.mu.Lock()
			sent += len(chunk.Encoded)
			a.r.mu.Unlock()
		}
	}
	a.r.mu.Unlock()
	if err := windows.Start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	if err := windows.Write(id, encoded("go\n")); err != nil {
		t.Fatal(err)
	}
	held(t, a, id, "300000")
	passMount(t, a)
	a.r.mu.Lock()
	defer a.r.mu.Unlock()
	if sent == 0 || sent > 256<<10 {
		t.Fatalf("the page was sent %d bytes it never drew", sent)
	}
}

type ackRefuser struct {
	qroutonv1.TerminalServiceClient
	err error
}

func (a ackRefuser) Ack(context.Context, *qroutonv1.AckRequest, ...grpc.CallOption) (*qroutonv1.AckResponse, error) {
	return nil, a.err
}

// Catches an error for every ack a new window sends to a daemon that predates
// them, or that its page sends as a stream or daemon goes, and a real refusal
// swallowed with them.
func TestAckIsQuietAboutWhatNobodyAwaits(t *testing.T) {
	t.Parallel()
	refused := errors.New("refused")
	for _, tc := range []struct{ answer, want error }{
		{status.Error(codes.Unimplemented, "unknown method Ack"), nil},
		{api.ToStatus(api.ErrNoSubscriber), nil},
		{api.ToStatus(api.ErrLifetime), nil},
		{api.ToStatus(api.ErrAckAhead), api.ErrAckAhead},
		{api.ToStatus(refused), refused},
	} {
		terminals := newTerminals(ackRefuser{err: tc.answer})
		for _, err := range []error{(&Term{terminals: terminals}).Ack("term-1", "life", 1), (&Windows{terminals: terminals}).Ack("window-1", "life", 1)} {
			if (err == nil) != (tc.want == nil) || (tc.want == api.ErrAckAhead && !errors.Is(err, api.ErrAckAhead)) {
				t.Fatalf("an ack answered %v = %v, want %v", tc.answer, err, tc.want)
			}
		}
	}
}
