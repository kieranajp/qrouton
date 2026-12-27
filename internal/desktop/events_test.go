package desktop

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"log"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/api/pagetest"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/status"
	"go.uber.org/goleak"
	"google.golang.org/grpc"
	"google.golang.org/grpc/metadata"
)

func filled[T any]() T {
	var v T
	pagetest.FillGo(&v)
	return v
}

// translated serves a core whose hub the test drives, with the translator
// emitting to r.
func translated(t *testing.T) (*api.Hub, *fakeRenderer) {
	t.Helper()
	opts, _ := testOptions(t)
	opts.Config = &config.Config{Root: opts.Root}
	r := newFakeRenderer()
	kernel := testWorkbench(t, r, &opts)
	// Synthetic events have no owning session. Subscribe to the whole workbench.
	served, err := serverOf(kernel)(opts.Socket, api.Build(""))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(served.Close)
	reg := &registration{workbench: qroutonv1.NewWorkbenchServiceClient(served.Conn), request: &qroutonv1.HelloRequest{Protocol: api.ProtocolVersion, Build: api.Build(""), ClientName: applicationName}}
	if _, err := reg.hello(t.Context()); err != nil {
		t.Fatal(err)
	}
	tr := &translator{link: unlinked(), reg: reg, events: qroutonv1.NewEventServiceClient(api.IdentifiedBy(served.Conn, reg.id)), emit: r.Emit}
	stream, err := tr.subscribe(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	go func() {
		for {
			resp, err := stream.Recv()
			if err != nil {
				return
			}
			tr.deliver(resp.GetEvent())
		}
	}()
	return hubOf(kernel), r
}

func emitted(t *testing.T, r *fakeRenderer, name string) []byte {
	t.Helper()
	var payload any
	waitFor(t, name, func() bool {
		r.mu.Lock()
		defer r.mu.Unlock()
		var ok bool
		payload, ok = r.events[name]
		return ok
	})
	out, err := json.Marshal(payload)
	if err != nil {
		t.Fatal(err)
	}
	return out
}

// emittedSame waits for the page JSON under name to equal want. The served core
// pushes its own chrome and dashboard under the same names, so the latest payload
// may be one of those for a while.
func emittedSame(t *testing.T, r *fakeRenderer, name string, want []byte) {
	t.Helper()
	var wanted any
	if err := json.Unmarshal(want, &wanted); err != nil {
		t.Fatal(err)
	}
	var last []byte
	deadline := time.Now().Add(waitCeiling)
	for time.Now().Before(deadline) {
		r.mu.Lock()
		payload, ok := r.events[name]
		r.mu.Unlock()
		if ok {
			var err error
			if last, err = json.Marshal(payload); err != nil {
				t.Fatal(err)
			}
			var got any
			if json.Unmarshal(last, &got) == nil && reflect.DeepEqual(got, wanted) {
				return
			}
		}
		time.Sleep(5 * time.Millisecond)
	}
	if last == nil {
		t.Fatalf("timed out waiting for %s", name)
	}
	pagetest.Same(t, last, want)
}

func marshalled(t *testing.T, v any) []byte {
	t.Helper()
	out, err := json.Marshal(v)
	if err != nil {
		t.Fatal(err)
	}
	return out
}

// Catches an event whose page payload drifts from what the core's own type
// marshalled to, or that reaches the page under another name.
func TestEveryEventPageJSONMatchesTheCoreType(t *testing.T) {
	hub, r := translated(t)
	ollama, fields, tree := filled[core.OllamaStatus](), filled[status.Fields](), filled[status.AgentTree]()
	surfaces, doc, diagram := filled[core.Surfaces](), filled[core.Document](), filled[core.RenderedDiagram]()
	refresh, progress, dashboard := filled[core.RefreshEvent](), filled[core.ProgressEvent](), filled[core.DashboardStatus]()
	for _, tc := range []struct {
		name    string
		publish func()
		want    any
	}{
		{ollamaEvent, func() { hub.Ollama(ollama) }, ollama},
		{chromeEvent, func() { hub.Chrome(fields) }, fields},
		{dashboardEvent, func() { hub.Dashboard(dashboard) }, dashboard},
		{agentTreeEvent + "octopus", func() { hub.AgentTree("octopus", tree) }, tree},
		{windowsEvent, func() { hub.WindowsOpened(surfaces) }, surfaces},
		{windowContentEvent + "window-3", func() { hub.WindowContent("window-3", doc) }, doc},
		{windowDiagramEvent + "window-4", func() { hub.WindowDiagram("window-4", diagram) }, diagram},
		{reposRefreshEvent, func() { hub.RepositoryRefresh(refresh) }, refresh},
		{assemblyProgressEvent, func() { hub.AssemblyProgress(progress) }, progress},
		{assemblyRequestedEvent, func() { hub.AssemblyRequested("https://linear.app/x", nil) }, "https://linear.app/x"},
		{orgsChangedEvent, func() { hub.OrgsChanged([]string{"acme", "beta"}) }, []string{"acme", "beta"}},
		{uiScaleEvent, func() { hub.UIScale(110) }, 110},
	} {
		t.Run(tc.name, func(t *testing.T) {
			tc.publish()
			emittedSame(t, r, tc.name, marshalled(t, tc.want))
		})
	}
}

func translatedTerminals(t *testing.T) (*api.Hub, *fakeRenderer, string, string) {
	t.Helper()
	a := newAdapterWorkbench(t)
	conversation, tab := a.conversation(t), a.shell(t, "exec cat")
	for _, id := range []string{conversation, tab} {
		if _, err := a.in.terminals.Attach(t.Context(), &qroutonv1.AttachRequest{TerminalId: id}); err != nil {
			t.Fatal(err)
		}
	}
	passMount(t, a)
	a.r.mu.Lock()
	delete(a.r.events, ptyDataEvent+conversation)
	delete(a.r.events, windowDataEvent+tab)
	a.r.mu.Unlock()
	return hubOf(a.kernel), a.r, conversation, tab
}

// Catches a terminal data event whose encoded, replay, first or exit_code
// differ from what the old Chunk sent for the same bytes, frozen before it went,
// or that arrives under the other kind of terminal's name.
func TestTerminalOutputPageJSONMatchesTheOldChunk(t *testing.T) {
	hub, r, conversation, tab := translatedTerminals(t)
	hub.TerminalExit(core.TerminalConversation, conversation, 3)
	hub.TerminalExit(core.TerminalTab, tab, 4)
	emittedSame(t, r, ptyExitEvent+conversation, marshalled(t, 3))
	emittedSame(t, r, windowExitEvent+tab, marshalled(t, 4))
	code := 2
	hub.TerminalOutput(core.TerminalTab, tab, core.Output{Data: []byte("\x1b[31mred\xff"), Replay: true, First: true, ExitCode: &code})
	hub.TerminalOutput(core.TerminalConversation, conversation, core.Output{Data: []byte("live")})
	page := map[string]map[string]any{}
	for name, event := range map[string]string{"replay": windowDataEvent + tab, "live": ptyDataEvent + conversation} {
		var got map[string]any
		if err := json.Unmarshal(emitted(t, r, event), &got); err != nil {
			t.Fatal(err)
		}
		chunk := map[string]any{}
		for _, key := range []string{"encoded", "replay", "first", "exit_code"} {
			if value, ok := got[key]; ok && value != false && value != nil {
				chunk[key] = value
			}
		}
		page[name] = chunk
	}
	pagetest.Golden(t, filepath.Join("testdata", "pagejson", "chunks.json"), marshalled(t, page))
}

// Catches a translator or subscriber goroutine that outlives Close.
func TestClosingWithALiveTranslatorLeavesNoGoroutine(t *testing.T) {
	defer goleak.VerifyNone(t, goleak.IgnoreCurrent())
	opts, _ := testOptions(t)
	opts.Config = &config.Config{Root: opts.Root}
	r := newFakeRenderer()
	hub := api.NewHub()
	remote := api.NewRemote(hub)
	kernel := core.New(coreOptions(opts, func() {}), remote, hub)
	in, err := startInProcess(func(socket, build string) (*api.InProcess, error) { return api.Serve(kernel, remote, socket, build) },
		opts.Socket, "", r.Emit, newLocalClient(r, opts.Launcher, nil))
	if err != nil {
		t.Fatal(err)
	}
	hub.UIScale(90)
	emitted(t, r, uiScaleEvent)
	in.Close()
}

func TestSnapshotCoversOnlyStateThroughItsSequence(t *testing.T) {
	tr := translator{covered: 9}
	state := &qroutonv1.Event{Seq: 9, Payload: &qroutonv1.Event_Chrome{Chrome: &qroutonv1.ChromeFields{}}}
	if !tr.coveredBySnapshot(state) {
		t.Fatal("buffered chrome would overwrite the snapshot")
	}
	state.Seq++
	call := &qroutonv1.Event{Seq: 8, Payload: &qroutonv1.Event_CapabilityRequest{CapabilityRequest: &qroutonv1.CapabilityRequest{}}}
	if tr.coveredBySnapshot(state) || tr.coveredBySnapshot(call) {
		t.Fatal("snapshot swallowed new state or an outstanding call")
	}
}

// scriptedEvents answers Subscribe and Snapshot from a script and remembers
// the context each stream was opened with.
type scriptedEvents struct {
	qroutonv1.EventServiceClient
	mu        sync.Mutex
	opened    []context.Context
	snapshots []*qroutonv1.EventServiceSnapshotResponse
	asked     int
	events    chan *qroutonv1.Event
}

type scriptedStream struct {
	grpc.ServerStreamingClient[qroutonv1.SubscribeResponse]
	ctx    context.Context
	events chan *qroutonv1.Event
}

func (s *scriptedEvents) Subscribe(ctx context.Context, _ *qroutonv1.SubscribeRequest, _ ...grpc.CallOption) (grpc.ServerStreamingClient[qroutonv1.SubscribeResponse], error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.opened = append(s.opened, ctx)
	return &scriptedStream{ctx: ctx, events: s.events}, nil
}

// Snapshot fails when its script has nil next, and repeats the last one.
func (s *scriptedEvents) Snapshot(context.Context, *qroutonv1.EventServiceSnapshotRequest, ...grpc.CallOption) (*qroutonv1.EventServiceSnapshotResponse, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	next := s.snapshots[min(s.asked, len(s.snapshots)-1)]
	s.asked++
	if next == nil {
		return nil, errors.New("snapshot refused")
	}
	return next, nil
}

func (s *scriptedStream) Header() (metadata.MD, error) {
	return metadata.Pairs(api.SeqHeader, "1"), nil
}

func (s *scriptedStream) Recv() (*qroutonv1.SubscribeResponse, error) {
	select {
	case event := <-s.events:
		return &qroutonv1.SubscribeResponse{Event: event}, nil
	case <-s.ctx.Done():
		return nil, s.ctx.Err()
	}
}

type noTerminals struct{ qroutonv1.WindowServiceClient }

func (noTerminals) ListTerminals(context.Context, *qroutonv1.ListTerminalsRequest, ...grpc.CallOption) (*qroutonv1.ListTerminalsResponse, error) {
	return &qroutonv1.ListTerminalsResponse{}, nil
}

func scripted(t *testing.T, script *scriptedEvents, emit emitter) {
	t.Helper()
	script.events = make(chan *qroutonv1.Event, 8)
	tr := &translator{link: unlinked(), events: script, chrome: &Chrome{}, windows: noTerminals{}, terminals: newTerminals(nil), emit: emit}
	ctx, cancel := context.WithCancel(t.Context())
	stream, err := tr.subscribe(ctx)
	if err != nil {
		t.Fatal(err)
	}
	done := make(chan struct{})
	go func() {
		defer close(done)
		tr.run(ctx, stream)
	}()
	t.Cleanup(func() { cancel(); <-done })
}

func chromeEventAt(seq uint64, slug, identity string) *qroutonv1.Event {
	return &qroutonv1.Event{Seq: seq, Payload: &qroutonv1.Event_Chrome{Chrome: &qroutonv1.ChromeFields{Slug: slug, Identity: identity}}}
}

// Catches a stream left open on the server when its snapshot fails, and a
// window that stops updating with nothing in its log to say why.
func TestAFailedSnapshotEndsItsStreamAndIsLoggedOnce(t *testing.T) {
	var logged bytes.Buffer
	log.SetOutput(&logged)
	t.Cleanup(func() { log.SetOutput(os.Stderr) })
	script := &scriptedEvents{snapshots: []*qroutonv1.EventServiceSnapshotResponse{nil, nil, {Seq: 1}}}
	delivered := make(chan struct{}, 1)
	scripted(t, script, func(name string, _ any) {
		if name == uiScaleEvent {
			delivered <- struct{}{}
		}
	})
	script.events <- &qroutonv1.Event{Seq: 2, Payload: &qroutonv1.Event_UiScale{UiScale: &qroutonv1.UIScaleChanged{Scale: 120}}}
	select {
	case <-delivered:
	case <-time.After(waitCeiling):
		t.Fatal("the translator never recovered")
	}
	script.mu.Lock()
	defer script.mu.Unlock()
	if len(script.opened) != 3 || script.opened[0].Err() == nil || script.opened[1].Err() == nil || script.opened[2].Err() != nil {
		t.Fatalf("%d streams opened, want the first two of three ended", len(script.opened))
	}
	if got := strings.Count(logged.String(), "snapshot refused"); got != 1 {
		t.Fatalf("logged the failure %d times:\n%s", got, logged.String())
	}
}

// Catches a chrome queued before the snapshot drawn over it, and one naming
// another session drawn without that session's tabs and tree.
func TestTheStreamSkipsCoveredChromeAndSnapshotsANewSession(t *testing.T) {
	at := func(seq uint64, slug, identity string) *qroutonv1.EventServiceSnapshotResponse {
		return &qroutonv1.EventServiceSnapshotResponse{Seq: seq, Chrome: &qroutonv1.ChromeFields{Slug: slug, Identity: identity}}
	}
	script := &scriptedEvents{snapshots: []*qroutonv1.EventServiceSnapshotResponse{at(9, "eel", "nine"), at(12, "otter", "twelve")}}
	drawn := make(chan string, 8)
	scripted(t, script, func(name string, payload any) {
		if name != chromeEvent {
			return
		}
		var fields struct{ Identity string }
		_ = json.Unmarshal(payload.(json.RawMessage), &fields)
		drawn <- fields.Identity
	})
	script.events <- chromeEventAt(8, "eel", "stale")
	script.events <- chromeEventAt(10, "eel", "ten")
	script.events <- chromeEventAt(11, "otter", "bare")
	script.events <- chromeEventAt(13, "otter", "thirteen")
	for _, want := range []string{"nine", "ten", "twelve", "thirteen"} {
		select {
		case got := <-drawn:
			if got != want {
				t.Fatalf("the page drew %q, want %q", got, want)
			}
		case <-time.After(waitCeiling):
			t.Fatalf("the page never drew %q", want)
		}
	}
}

// toldStream ends with why the core went, after one more event.
type toldStream struct {
	grpc.ServerStreamingClient[qroutonv1.SubscribeResponse]
	left int
}

func (s *toldStream) Recv() (*qroutonv1.SubscribeResponse, error) {
	if s.left--; s.left >= 0 {
		return &qroutonv1.SubscribeResponse{}, nil
	}
	return nil, api.ToStatus(api.ErrWorkbenchStopped)
}

type deadSnapshots struct{ qroutonv1.EventServiceClient }

func (deadSnapshots) Snapshot(context.Context, *qroutonv1.EventServiceSnapshotRequest, ...grpc.CallOption) (*qroutonv1.EventServiceSnapshotResponse, error) {
	return nil, daemonGone
}

// Catches a window starting a daemon the user has just stopped, because the
// call it was making met the closed socket first.
func TestAStoppedDaemonStaysStoppedWhenACallMeetsTheClosedSocketFirst(t *testing.T) {
	var alerts []string
	ctx, cancel := context.WithCancel(t.Context())
	link := newDaemonLink("/s/old.sock", &scriptedReviver{}, func(text string) { alerts = append(alerts, text); cancel() }, func() {})
	(&translator{link: link, events: deadSnapshots{}}).run(ctx, &eventStream{ServerStreamingClient: &toldStream{left: 1}, end: func() {}})
	if len(alerts) != 1 || alerts[0] != stoppedDaemonAlert {
		t.Fatalf("the user heard %q", alerts)
	}
}
