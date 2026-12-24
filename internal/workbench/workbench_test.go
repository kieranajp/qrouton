package workbench

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
)

func TestHandleRoundTripsAcrossExecBoundary(t *testing.T) {
	h := Handle{Socket: "/tmp/qrouton/501/abc123.sock", SessionRoot: "/sessions/my-session"}
	got, err := ParseHandle(h.Marshal())
	if err != nil {
		t.Fatal(err)
	}
	if got != h {
		t.Fatalf("round-trip = %#v, want %#v", got, h)
	}
}

func TestBugReportSocketRoundTrip(t *testing.T) {
	socket, requests := echoServer(t, func(req Request) Response {
		return Response{BugReport: &BugReport{ID: req.ID, Status: BugReportPending, Message: "Review"}}
	})
	host := newClient(socket).(BugReportHost)
	req := BugReportRequest{ID: "one", Title: "title", Body: "\n body ", Deadline: time.Now().Add(time.Minute).Round(time.Second)}
	if _, err := host.QueueBugReport(context.Background(), req); err != nil {
		t.Fatal(err)
	}
	if _, err := host.BugReportStatus(context.Background(), req.ID); err != nil {
		t.Fatal(err)
	}
	if _, err := host.CancelBugReport(context.Background(), req.ID); err != nil {
		t.Fatal(err)
	}
	for _, op := range []string{OpQueueBugReport, OpBugReportStatus, OpCancelBugReport} {
		got := <-requests
		if got.Op != op || got.ID != req.ID {
			t.Fatalf("request: %+v", got)
		}
		if op == OpQueueBugReport && (got.BugReport == nil || got.BugReport.Title != req.Title || got.BugReport.Body != req.Body || !got.BugReport.Deadline.Equal(req.Deadline)) {
			t.Fatalf("payload: %+v", got)
		}
	}
}

func TestBugReportSocketRejectsMalformedOutcomes(t *testing.T) {
	for _, report := range []*BugReport{nil, {}, {ID: "other", Status: BugReportPending, Message: "Review"}, {ID: "one", Status: "approved", Message: "No"}, {ID: "one", Status: BugReportCreated, Message: "Created"}} {
		socket, _ := echoServer(t, func(Request) Response { return Response{BugReport: report} })
		host := newClient(socket).(BugReportHost)
		for _, call := range []func() (BugReport, error){
			func() (BugReport, error) { return host.BugReportStatus(context.Background(), "one") },
			func() (BugReport, error) { return host.CancelBugReport(context.Background(), "one") },
			func() (BugReport, error) {
				return host.QueueBugReport(context.Background(), BugReportRequest{ID: "one"})
			},
		} {
			if _, err := call(); !errors.Is(err, ErrBugReportUnavailable) {
				t.Fatalf("%+v: %v", report, err)
			}
		}
	}
}

func TestParseHandleRejectsGarbageAndMissingIdentity(t *testing.T) {
	if _, err := ParseHandle("not json"); err == nil {
		t.Fatal("accepted malformed handle")
	}
	if _, err := ParseHandle(`{"socket":"/tmp/s.sock"}`); !errors.Is(err, ErrHandleIncomplete) {
		t.Fatal("accepted handle without a session root")
	}
	if _, err := ParseHandle(`{"session_root":"/s"}`); !errors.Is(err, ErrHandleIncomplete) {
		t.Fatal("accepted handle without a socket")
	}
}

// macOS caps a unix socket path at 104 bytes, which is why the address is not
// derived from the session directory.
func TestNewSocketPathStaysWellInsideTheUnixPathLimit(t *testing.T) {
	path, err := NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	if len(path) > 104 {
		t.Fatalf("socket path is %d bytes: %q", len(path), path)
	}
	if !strings.HasSuffix(path, socketSuffix) {
		t.Fatalf("socket path %q is not a socket", path)
	}
	info, err := os.Stat(filepath.Dir(path))
	if err != nil {
		t.Fatal("socket directory was not created:", err)
	}
	if info.Mode().Perm() != 0o700 {
		t.Fatalf("socket directory mode = %v, want %v", info.Mode().Perm(), os.FileMode(0o700))
	}
	second, err := NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	if second == path {
		t.Fatal("two desktop processes were handed the same address")
	}
}

// The client is the only encoder of the wire format, so its request shape and
// its reading of a reply are pinned against a listener rather than a mock.
func TestClientSendsOneRequestPerConnectionAndReadsItsAnswer(t *testing.T) {
	socket, requests := echoServer(t, func(req Request) Response {
		switch req.Op {
		case OpOpen:
			return Response{ID: "window-1"}
		case OpRead:
			return Response{Text: "listening on :3000"}
		case OpViewport:
			switch req.ID {
			case "unsupported":
				return Response{}
			case "unavailable":
				return Response{Viewport: &DocumentViewport{Source: "plan.md"}}
			case "empty":
				return Response{Viewport: &DocumentViewport{
					Source: "plan.md", Available: true, Selected: true,
				}}
			default:
				return Response{Viewport: &DocumentViewport{
					Source: "plan.md", Available: true, Selected: true,
					Intervals: []LineInterval{{Line: 3, To: 5}, {Line: 9, To: 9}},
				}}
			}
		case OpExists:
			return Response{Exists: true}
		case OpList:
			return Response{IDs: []string{"window-1", "window-2"}}
		}
		return Response{}
	})
	host := newClient(socket)
	ctx := context.Background()

	id, err := host.Open(ctx, WindowOptions{Kind: KindTerminal, Label: "dev", Command: []string{"npm", "run", "dev"}, Select: true})
	if err != nil {
		t.Fatal(err)
	}
	if id != "window-1" {
		t.Fatalf("Open returned %q", id)
	}
	text, err := host.Read(ctx, id, true)
	if err != nil || text.Text != "listening on :3000" || text.Terminal != nil {
		t.Fatalf("Read = %q, %v", text.Text, err)
	}
	unsupported, err := host.Viewport(ctx, "unsupported")
	if err != nil || unsupported != nil {
		t.Fatalf("unsupported Viewport = %+v, %v", unsupported, err)
	}
	unavailable, err := host.Viewport(ctx, "unavailable")
	if err != nil || unavailable == nil || unavailable.Available || unavailable.Selected || unavailable.Intervals == nil {
		t.Fatalf("unavailable Viewport = %+v, %v", unavailable, err)
	}
	empty, err := host.Viewport(ctx, "empty")
	if err != nil || empty == nil || !empty.Available || !empty.Selected || empty.Intervals == nil || len(empty.Intervals) != 0 {
		t.Fatalf("measured-empty Viewport = %+v, %v", empty, err)
	}
	measured, err := host.Viewport(ctx, "measured")
	if err != nil || measured == nil || len(measured.Intervals) != 2 || measured.Intervals[1] != (LineInterval{Line: 9, To: 9}) {
		t.Fatalf("measured Viewport = %+v, %v", measured, err)
	}
	live, err := host.Exists(ctx, id)
	if err != nil || !live {
		t.Fatalf("Exists = %v, %v", live, err)
	}
	ids, err := host.List(ctx)
	if err != nil || len(ids) != 2 {
		t.Fatalf("List = %v, %v", ids, err)
	}
	if err := host.Close(ctx, id); err != nil {
		t.Fatal(err)
	}

	got := <-requests
	if got.Op != OpOpen || got.Options == nil || got.Options.Kind != KindTerminal || got.Options.Label != "dev" || !got.Options.Select {
		t.Fatalf("open request = %+v", got)
	}
	for _, want := range []struct {
		op    string
		check func(Request) bool
	}{
		{OpRead, func(r Request) bool { return r.ID == "window-1" && r.Full }},
		{OpViewport, func(r Request) bool { return r.ID == "unsupported" }},
		{OpViewport, func(r Request) bool { return r.ID == "unavailable" }},
		{OpViewport, func(r Request) bool { return r.ID == "empty" }},
		{OpViewport, func(r Request) bool { return r.ID == "measured" }},
		{OpExists, func(r Request) bool { return r.ID == "window-1" }},
		{OpList, func(r Request) bool { return true }},
		{OpClose, func(r Request) bool { return r.ID == "window-1" }},
	} {
		got := <-requests
		if got.Op != want.op || !want.check(got) {
			t.Fatalf("%s request = %+v", want.op, got)
		}
	}
}

// An answer carrying an error is the desktop process refusing, not the
// transport failing, so the caller must see the reason rather than a dial error.
func TestClientSurfacesTheAnswersError(t *testing.T) {
	socket, _ := echoServer(t, func(Request) Response {
		return Response{Error: "no window with id \"window-9\""}
	})
	_, err := newClient(socket).Read(context.Background(), "window-9", false)
	if err == nil || !strings.Contains(err.Error(), "window-9") {
		t.Fatalf("Read error = %v, want the desktop process's own reason", err)
	}
}

func TestOpenTicketUsesTheTypedProcessRequest(t *testing.T) {
	socket, requests := echoServer(t, func(req Request) Response {
		if req.Op == OpOpenTicket {
			return Response{Outcome: "queued"}
		}
		return Response{}
	})
	outcome, err := OpenTicket(context.Background(), socket, "https://linear.app/issue/LIF-2841", "Fix it")
	if err != nil || outcome != "queued" {
		t.Fatalf("OpenTicket = %q, %v", outcome, err)
	}
	got := <-requests
	if got.Op != OpOpenTicket || got.Ticket == nil ||
		got.Ticket.URL != "https://linear.app/issue/LIF-2841" || got.Ticket.Prompt != "Fix it" {
		t.Fatalf("request = %+v", got)
	}
}

func TestRunnerGenerationAndDelegatedLifecycleUseTypedRequests(t *testing.T) {
	socket, requests := echoServer(t, func(Request) Response { return Response{} })
	handle := Handle{Socket: socket, SessionRoot: "/sessions/octopus"}
	ctx := context.Background()
	if err := handle.RunnerGeneration(ctx, "claude", 3); err != nil {
		t.Fatal(err)
	}
	at := time.Date(2026, 8, 28, 12, 30, 0, 0, time.UTC)
	event := DelegatedLifecycleRequest{
		Provider: "claude", Generation: 3, Kind: "start", ID: "agent-7",
		Type: "qrouton-research-lead", ParentID: "root", Timestamp: at,
	}
	if err := handle.DelegatedLifecycle(ctx, event); err != nil {
		t.Fatal(err)
	}
	if got := <-requests; got.Op != OpRunnerGeneration || got.RunnerGeneration == nil ||
		got.RunnerGeneration.Provider != "claude" || got.RunnerGeneration.Generation != 3 {
		t.Fatalf("generation request = %+v", got)
	}
	if got := <-requests; got.Op != OpDelegatedLifecycle || got.Lifecycle == nil || *got.Lifecycle != event {
		t.Fatalf("lifecycle request = %+v, want %+v", got, event)
	}
}

// A window id the desktop process answered without is an orphan the caller
// could never address again.
func TestClientRejectsAnOpenWithNoWindowID(t *testing.T) {
	socket, _ := echoServer(t, func(Request) Response { return Response{} })
	if _, err := newClient(socket).Open(context.Background(), WindowOptions{}); !errors.Is(err, ErrWindowIDUnavailable) {
		t.Fatalf("Open error = %v, want ErrWindowIDUnavailable", err)
	}
}

func TestClientReportsAnAbsentWorkbench(t *testing.T) {
	host := newClient("/tmp/qrouton/does-not-exist.sock")
	if _, err := host.List(context.Background()); !errors.Is(err, ErrWorkbenchUnreachable) {
		t.Fatalf("List error = %v, want ErrWorkbenchUnreachable", err)
	}
}

func TestAnsweredSeesOnlyALiveSocket(t *testing.T) {
	socket, _ := echoServer(t, func(Request) Response { return Response{} })
	if !Answered(socket) {
		t.Fatalf("Answered(%q) = false while a listener is serving it", socket)
	}
	absent := socket + socketSuffix
	if Answered(absent) {
		t.Fatalf("Answered(%q) = true with nothing listening", absent)
	}
}

// An unpublished socket that answers is a workbench from before endpoint
// publication: discovery reports it as legacy rather than as nothing at all, so
// a second one does not launch over it.
func TestDiscoveryFindsALiveUnpublishedSocket(t *testing.T) {
	dir := shortSocketDir(t)
	listenAt(t, filepath.Join(dir, "live"+socketSuffix))
	if got := discover(dir); got.Legacy != true || got.Socket != "" {
		t.Fatalf("discover = %+v, want a legacy workbench and no published endpoint", got)
	}
}

// A stale socket file left there makes every later launch think a workbench is
// already up; a process log beside it is the only record of why one died.
func TestDiscoverySweepsStaleSockets(t *testing.T) {
	dir := t.TempDir()
	if got := discover(filepath.Join(dir, "absent")); got.Socket != "" || got.Legacy {
		t.Fatalf("discover = %+v for a directory that does not exist", got)
	}
	dead := filepath.Join(dir, "dead"+socketSuffix)
	log := ProcessLog(dead)
	if err := os.WriteFile(dead, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(log, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if got := discover(dir); got.Socket != "" || got.Legacy {
		t.Fatalf("discover = %+v with only a socket nothing answers on", got)
	}
	if _, err := os.Stat(dead); !os.IsNotExist(err) {
		t.Fatalf("stale socket survived: %v", err)
	}
	if _, err := os.Stat(log); err != nil {
		t.Fatalf("process log was swept along with the stale socket: %v", err)
	}
}

func TestDiscoveryPrefersThePublishedProcessSocket(t *testing.T) {
	dir := shortSocketDir(t)
	process := filepath.Join(dir, "process"+socketSuffix)
	session := filepath.Join(dir, "session"+socketSuffix)
	listenAt(t, process)
	listenAt(t, session)
	descriptor := processDescriptor{Version: descriptorVersion, Socket: process, PID: 123}
	if err := publish(dir, descriptor); err != nil {
		t.Fatal(err)
	}
	got := discover(dir)
	if got.Socket != process || got.Legacy {
		t.Fatalf("discover = %+v, want only the published process socket", got)
	}
	info, err := os.Stat(filepath.Join(dir, activeName))
	if err != nil {
		t.Fatal(err)
	}
	if info.Mode().Perm() != descriptorMode {
		t.Fatalf("descriptor mode = %v, want %v", info.Mode().Perm(), os.FileMode(descriptorMode))
	}
}

func TestPublishedRequiresTheLiveDescriptorToNameTheSocket(t *testing.T) {
	dir := shortSocketDir(t)
	process := filepath.Join(dir, "process"+socketSuffix)
	other := filepath.Join(dir, "other"+socketSuffix)
	listenAt(t, process)
	listenAt(t, other)
	if published(dir, process) {
		t.Fatal("an unpublished listener reported ready")
	}
	if err := publish(dir, processDescriptor{Version: descriptorVersion, Socket: other, PID: 1}); err != nil {
		t.Fatal(err)
	}
	if published(dir, process) {
		t.Fatal("a listener named by another descriptor reported ready")
	}
	if err := publish(dir, processDescriptor{Version: descriptorVersion, Socket: process, PID: 2}); err != nil {
		t.Fatal(err)
	}
	if !published(dir, process) {
		t.Fatal("the live published process endpoint did not report ready")
	}
}

func TestDiscoverySweepsAStaleDescriptorAndReportsLegacySockets(t *testing.T) {
	dir := shortSocketDir(t)
	dead := filepath.Join(dir, "dead"+socketSuffix)
	if err := os.WriteFile(dead, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := publish(dir, processDescriptor{Version: descriptorVersion, Socket: dead, PID: 123}); err != nil {
		t.Fatal(err)
	}
	legacy := filepath.Join(dir, "legacy"+socketSuffix)
	listenAt(t, legacy)

	got := discover(dir)
	if got.Socket != "" || !got.Legacy {
		t.Fatalf("discover = %+v, want a legacy workbench", got)
	}
	for _, path := range []string{filepath.Join(dir, activeName), dead} {
		if _, err := os.Stat(path); !os.IsNotExist(err) {
			t.Fatalf("stale path %q survived: %v", path, err)
		}
	}
}

func TestUnpublishCannotRemoveAReplacementDescriptor(t *testing.T) {
	dir := shortSocketDir(t)
	old := processDescriptor{Version: descriptorVersion, Socket: filepath.Join(dir, "old"+socketSuffix), PID: 1}
	fresh := processDescriptor{Version: descriptorVersion, Socket: filepath.Join(dir, "fresh"+socketSuffix), PID: 2}
	if err := publish(dir, old); err != nil {
		t.Fatal(err)
	}
	if err := publish(dir, fresh); err != nil {
		t.Fatal(err)
	}
	unpublish(dir, old)
	got, _, ok := readDescriptor(dir)
	if !ok || got != fresh {
		t.Fatalf("descriptor after old process exit = %+v, %v; want %+v", got, ok, fresh)
	}
	unpublish(dir, fresh)
	if _, err := os.Stat(filepath.Join(dir, activeName)); !os.IsNotExist(err) {
		t.Fatalf("fresh descriptor survived its own unpublish: %v", err)
	}
}

func TestStaleDescriptorRemovalCannotRaceAReplacementPublication(t *testing.T) {
	dir := shortSocketDir(t)
	old := processDescriptor{Version: descriptorVersion, Socket: filepath.Join(dir, "old"+socketSuffix), PID: 1}
	fresh := processDescriptor{Version: descriptorVersion, Socket: filepath.Join(dir, "fresh"+socketSuffix), PID: 2}
	if err := publish(dir, old); err != nil {
		t.Fatal(err)
	}
	listenAt(t, fresh.Socket)
	start := make(chan struct{})
	var wg sync.WaitGroup
	wg.Add(2)
	go func() {
		defer wg.Done()
		<-start
		discover(dir)
	}()
	go func() {
		defer wg.Done()
		<-start
		if err := publish(dir, fresh); err != nil {
			t.Errorf("publish replacement: %v", err)
		}
	}()
	close(start)
	wg.Wait()
	got, _, ok := readDescriptor(dir)
	if !ok || got != fresh {
		t.Fatalf("descriptor after stale removal = %+v, %v; want %+v", got, ok, fresh)
	}
}

func TestDescriptorReplacementSurvivesConcurrentConditionalDeletion(t *testing.T) {
	dir := shortSocketDir(t)
	old := processDescriptor{Version: descriptorVersion, Socket: filepath.Join(dir, "old"+socketSuffix), PID: 1}
	fresh := processDescriptor{Version: descriptorVersion, Socket: filepath.Join(dir, "fresh"+socketSuffix), PID: 2}
	for range 50 {
		if err := publish(dir, old); err != nil {
			t.Fatal(err)
		}
		start := make(chan struct{})
		var wg sync.WaitGroup
		wg.Add(2)
		go func() {
			defer wg.Done()
			<-start
			unpublish(dir, old)
		}()
		go func() {
			defer wg.Done()
			<-start
			if err := publish(dir, fresh); err != nil {
				t.Errorf("publish replacement: %v", err)
			}
		}()
		close(start)
		wg.Wait()
		got, _, ok := readDescriptor(dir)
		if !ok || got != fresh {
			t.Fatalf("descriptor after concurrent replacement = %+v, %v; want %+v", got, ok, fresh)
		}
	}
}

func TestPublishRejectsAnEndpointOutsideThePerUserDirectory(t *testing.T) {
	dir := shortSocketDir(t)
	for _, descriptor := range []processDescriptor{
		{Version: descriptorVersion, Socket: filepath.Join(t.TempDir(), "foreign"+socketSuffix), PID: 1},
		{Version: descriptorVersion, Socket: filepath.Join(dir, "not-a-socket"), PID: 1},
		{Version: descriptorVersion + 1, Socket: filepath.Join(dir, "future"+socketSuffix), PID: 1},
	} {
		if err := publish(dir, descriptor); !errors.Is(err, ErrInvalidProcessDescriptor) {
			t.Fatalf("publish(%+v) = %v, want %v", descriptor, err, ErrInvalidProcessDescriptor)
		}
	}
}

func TestLaunchLockSerializesCriticalSections(t *testing.T) {
	dir := shortSocketDir(t)
	var inside atomic.Int64
	var overlapped atomic.Bool
	entered := make(chan struct{}, 2)
	release := make(chan struct{})
	done := make(chan error, 2)
	for range 2 {
		go func() {
			done <- withLaunchLock(dir, func() error {
				if inside.Add(1) != 1 {
					overlapped.Store(true)
				}
				entered <- struct{}{}
				<-release
				inside.Add(-1)
				return nil
			})
		}()
	}
	<-entered
	select {
	case <-entered:
		close(release)
		t.Fatal("both launch critical sections ran together")
	case <-time.After(100 * time.Millisecond):
	}
	close(release)
	for range 2 {
		if err := <-done; err != nil {
			t.Fatal(err)
		}
	}
	if overlapped.Load() {
		t.Fatal("launch lock allowed overlap")
	}
}

// shortSocketDir is where any test that binds a socket must put it: t.TempDir
// spells the test's own name into the path, and on macOS that overruns the
// 104-byte sun_path limit as "bind: invalid argument".
func shortSocketDir(t *testing.T) string {
	t.Helper()
	dir, err := os.MkdirTemp("/tmp", "qrwb")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	return dir
}

// listenAt serves a socket at path until the test ends.
func listenAt(t *testing.T, path string) {
	t.Helper()
	listener, err := net.Listen(socketNetwork, path)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = listener.Close() })
}

// echoServer answers each request with reply and records what it was asked.
func echoServer(t *testing.T, reply func(Request) Response) (socket string, requests chan Request) {
	t.Helper()
	socket, err := NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	listener, err := net.Listen(socketNetwork, socket)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		_ = listener.Close()
		_ = os.Remove(socket)
	})
	requests = make(chan Request, 16)
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			go func() {
				defer conn.Close()
				line, err := bufio.NewReader(conn).ReadBytes('\n')
				if err != nil {
					return
				}
				var req Request
				if err := json.Unmarshal(line, &req); err != nil {
					return
				}
				requests <- req
				answer, _ := json.Marshal(reply(req))
				_, _ = conn.Write(append(answer, '\n'))
			}()
		}
	}()
	return socket, requests
}

// The deadline travels with the request: the workbench never learns that the
// escalating agent gave up, so a request without it would draw a picker whose
// answer nothing is polling for.
func TestPickerCarriesItsSessionAndDeadlineOverTheSocket(t *testing.T) {
	socket, requests := echoServer(t, func(Request) Response { return Response{} })
	deadline := time.Now().Add(30 * time.Minute).Round(time.Millisecond)
	req := PickerRequest{SessionRoot: "/sessions/octopus", Name: "Webhook retry",
		Prefix: "fix", Deadline: deadline}
	if err := newClient(socket).Picker(context.Background(), req); err != nil {
		t.Fatal(err)
	}
	got := <-requests
	if got.Op != OpPicker || got.Root != "/sessions/octopus" || got.Picker == nil {
		t.Fatalf("picker request = %+v", got)
	}
	// A round-tripped time answers to a different location than the one that
	// made it, so the instant is what carries, not the struct.
	if got.Picker.SessionRoot != req.SessionRoot || got.Picker.Name != req.Name ||
		got.Picker.Prefix != req.Prefix || !got.Picker.Deadline.Equal(req.Deadline) {
		t.Fatalf("picker request = %+v, want %+v", *got.Picker, req)
	}
}

// A refusal is the workbench answering, not the transport failing.
func TestPickerSurfacesARefusalRatherThanADialError(t *testing.T) {
	socket, _ := echoServer(t, func(Request) Response {
		return Response{Error: "picker request carries no session root"}
	})
	err := newClient(socket).Picker(context.Background(), PickerRequest{Deadline: time.Now()})
	if err == nil {
		t.Fatal("a refused picker request succeeded")
	}
	if errors.Is(err, ErrWorkbenchUnreachable) {
		t.Fatalf("a refusal reported as a transport failure: %v", err)
	}
}

func TestFocusAssetRequiresAValidSelectionResponse(t *testing.T) {
	for _, selection := range []*AssetSelection{nil, {}, {CurrentIndex: 1, Count: 1}, {CurrentIndex: 2, Count: 1, Revision: 1}} {
		socket, _ := echoServer(t, func(req Request) Response { return Response{AssetSelection: selection} })
		if _, err := newClient(socket).FocusAsset(context.Background(), "asset", 1); !errors.Is(err, ErrAssetSelectionUnavailable) {
			t.Fatalf("selection %+v = %v", selection, err)
		}
	}
	socket, requests := echoServer(t, func(req Request) Response {
		return Response{AssetSelection: &AssetSelection{CurrentIndex: 3, Count: 3, Revision: 4}}
	})
	selected, err := newClient(socket).FocusAsset(context.Background(), "gallery", 3)
	if err != nil || selected.CurrentIndex != 3 {
		t.Fatalf("focus = %+v, %v", selected, err)
	}
	request := <-requests
	if request.Op != OpFocusAsset || request.ID != "gallery" || request.AssetFocus == nil || request.AssetFocus.Index != 3 {
		t.Fatalf("request = %+v", request)
	}
}

func TestReadSnapshotRoundTripsNullableAndZeroExitCodes(t *testing.T) {
	failure := 3
	for _, tc := range []struct {
		name   string
		status string
		code   *int
		wire   string
	}{
		{name: "document"},
		{name: "running", status: "running", wire: `"exit_code":null`},
		{name: "success", status: "succeeded", code: new(int), wire: `"exit_code":0`},
		{name: "failure", status: "failed", code: &failure, wire: `"exit_code":3`},
	} {
		t.Run(tc.name, func(t *testing.T) {
			response := Response{Text: "retained output"}
			if tc.status != "" {
				response.Terminal = &TerminalState{Status: tc.status, ExitCode: tc.code}
			}
			encoded, err := json.Marshal(response)
			if err != nil {
				t.Fatal(err)
			}
			if tc.wire != "" && !strings.Contains(string(encoded), tc.wire) {
				t.Fatalf("wire response = %s, want %s", encoded, tc.wire)
			}
			if tc.status == "" && strings.Contains(string(encoded), `"terminal"`) {
				t.Fatalf("document acquired terminal metadata: %s", encoded)
			}
			socket, _ := echoServer(t, func(Request) Response { return response })
			read, err := newClient(socket).Read(context.Background(), "window-1", true)
			if err != nil || read.Text != response.Text {
				t.Fatalf("read = %+v, %v", read, err)
			}
			if tc.status == "" {
				if read.Terminal != nil {
					t.Fatalf("document terminal = %+v", read.Terminal)
				}
				return
			}
			if read.Terminal == nil || read.Terminal.Status != tc.status || (read.Terminal.ExitCode == nil) != (tc.code == nil) {
				t.Fatalf("terminal state = %+v", read.Terminal)
			}
			if tc.code != nil && *read.Terminal.ExitCode != *tc.code {
				t.Fatalf("exit code = %d, want %d", *read.Terminal.ExitCode, *tc.code)
			}
		})
	}
}

func TestDiscoverDaemonAlongsideAnOldDesktop(t *testing.T) {
	dir := shortSocketDir(t)
	socket := filepath.Join(dir, "host.sock")
	rpc := GRPCPath(socket)
	if rpc != filepath.Join(dir, "host.grpc") || len(rpc) >= 104 {
		t.Fatalf("private address %q", rpc)
	}
	listenAt(t, rpc)
	if got := discover(dir); got != (Discovery{}) {
		t.Fatalf("gRPC listener counted as legacy: %+v", got)
	}
	listenAt(t, socket)
	descriptor := processDescriptor{Version: descriptorVersion, Socket: socket, PID: 1}
	if err := publish(dir, descriptor); err != nil {
		t.Fatal(err)
	}
	var wg sync.WaitGroup
	for range 8 {
		wg.Go(func() {
			if got := discover(dir); got != (Discovery{Socket: socket, GRPC: rpc}) {
				t.Errorf("discover = %+v", got)
			}
		})
	}
	wg.Wait()
	old := filepath.Join(dir, "old.sock")
	listenAt(t, old)
	if err := publish(dir, processDescriptor{Version: descriptorVersion, Socket: old, PID: 2}); err != nil {
		t.Fatal(err)
	}
	unpublish(dir, descriptor)
	if got := discover(dir); got != (Discovery{Socket: old}) {
		t.Fatalf("old desktop = %+v", got)
	}
}

// Catches a cleaner of old temporary files making a live daemon unreachable,
// and a daemon taking the endpoint back from its successor.
func TestRestorePublishesAgainOnlyWhatHasGone(t *testing.T) {
	previous := SetSocketRootForTest(shortSocketDir(t))
	t.Cleanup(func() { SetSocketRootForTest(previous) })
	own, err := NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	listenAt(t, own)
	if err := Publish(own); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(socketDir(), activeName)
	for _, damage := range []func() error{
		func() error { return os.Remove(path) },
		func() error { return os.WriteFile(path, []byte("{"), descriptorMode) },
	} {
		if err := damage(); err != nil {
			t.Fatal(err)
		}
		if err := Restore(own); err != nil || !Published(own) {
			t.Fatalf("restoring = %v, published %v", err, Published(own))
		}
	}
	successor, err := NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	listenAt(t, successor)
	if err := Publish(successor); err != nil {
		t.Fatal(err)
	}
	if err := Restore(own); err != nil || !Published(successor) {
		t.Fatalf("restoring over a live successor = %v, successor published %v", err, Published(successor))
	}
}

// Catches a daemon whose descriptor has gone passing for no workbench at all,
// and a dead one's sockets piling up.
func TestTheLegacyScanFindsEitherSocketAndClearsDeadPairs(t *testing.T) {
	dir := shortSocketDir(t)
	dead := filepath.Join(dir, "dead.sock")
	for _, path := range []string{dead, GRPCPath(dead)} {
		listener, err := net.ListenUnix(socketNetwork, &net.UnixAddr{Name: path, Net: socketNetwork})
		if err != nil {
			t.Fatal(err)
		}
		listener.SetUnlinkOnClose(false)
		_ = listener.Close()
	}
	if got := discover(dir); got != (Discovery{}) {
		t.Fatalf("dead sockets were discovered as %+v", got)
	}
	if left, _ := filepath.Glob(filepath.Join(dir, "dead.*")); len(left) != 0 {
		t.Fatalf("dead sockets left behind: %v", left)
	}
	live := filepath.Join(dir, "live.sock")
	if err := os.WriteFile(live, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	listenAt(t, GRPCPath(live))
	if got := discover(dir); !got.Legacy || got.Socket != "" {
		t.Fatalf("a daemon answering only gRPC was discovered as %+v", got)
	}
	if _, err := os.Stat(live); err != nil {
		t.Fatalf("cleared a live daemon's control socket: %v", err)
	}
}

// Catches one window's log truncating another's.
func TestEveryWindowGetsItsOwnLog(t *testing.T) {
	socket := "/run/q/501/ab.sock"
	first, second := WindowLog(socket), WindowLog(socket)
	if first == second || first == ProcessLog(socket) || filepath.Dir(first) != filepath.Dir(socket) || strings.HasSuffix(first, socketSuffix) {
		t.Fatalf("window logs %q and %q beside %q", first, second, ProcessLog(socket))
	}
}

// Catches a stop forgotten before the next daemon, or remembered after it.
func TestAStopIsRememberedUntilADaemonPublishes(t *testing.T) {
	socketLevels(t)
	if MarkedStopped() {
		t.Fatal("a new directory says the daemon was stopped")
	}
	if err := MarkStopped(); err != nil || !MarkedStopped() {
		t.Fatalf("after a stop, %v, marked %v", err, MarkedStopped())
	}
	Discover()
	socket, err := NewSocketPath()
	if err != nil || !MarkedStopped() {
		t.Fatalf("looking for a daemon forgot the stop: %v", err)
	}
	if err := Publish(socket); err != nil || MarkedStopped() {
		t.Fatalf("publishing gave %v, still marked %v", err, MarkedStopped())
	}
}

// socketLevels is a socket root of the test's own and the user's level below it.
func socketLevels(t *testing.T) (root, own string) {
	t.Helper()
	root = filepath.Join(shortSocketDir(t), "s")
	previous := SetSocketRootForTest(root)
	t.Cleanup(func() { SetSocketRootForTest(previous) })
	return root, filepath.Join(root, strconv.Itoa(os.Getuid()))
}
