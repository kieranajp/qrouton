package api

import (
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
	"google.golang.org/grpc/metadata"
	"google.golang.org/protobuf/proto"
)

func TestShowingAndLeavingASessionMovesOnlyItsViewer(t *testing.T) {
	root := t.TempDir()
	for _, slug := range []string{"otter", "eel"} {
		dir := filepath.Join(root, slug)
		if err := os.Mkdir(dir, 0700); err != nil {
			t.Fatal(err)
		}
		if err := session.WriteManifest(dir, session.Manifest{Slug: slug, Mode: session.ModeAssistant}); err != nil {
			t.Fatal(err)
		}
	}
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Remove(socket) })
	p, err := Start(core.Options{Root: root, Config: &config.Config{Root: root}, Launcher: &fakeLauncher{}}, socket, "test")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(p.Close)
	ctx := t.Context()
	view := func(follow bool) grpc.ClientConnInterface {
		t.Helper()
		conn := hello(t, p)
		stream, err := qroutonv1.NewEventServiceClient(conn).Subscribe(ctx, &qroutonv1.SubscribeRequest{Session: text(""), FollowHost: follow})
		if err != nil {
			t.Fatal(err)
		}
		if _, err := stream.Header(); err != nil {
			t.Fatal(err)
		}
		return conn
	}
	a, b, desktop := view(false), view(false), view(true)
	show := func(c grpc.ClientConnInterface, slug string) {
		t.Helper()
		if _, err := qroutonv1.NewSessionServiceClient(c).Show(ctx, &qroutonv1.SessionServiceShowRequest{Slug: slug}); err != nil {
			t.Fatal(err)
		}
	}
	check := func(c grpc.ClientConnInterface, slug string) {
		t.Helper()
		got, err := qroutonv1.NewWorkbenchServiceClient(c).CurrentSession(ctx, &qroutonv1.WorkbenchServiceCurrentSessionRequest{})
		if err != nil {
			t.Fatal(err)
		}
		want := ""
		if slug != "" {
			want = filepath.Join(root, slug)
		}
		if string(got.GetRoot()) != want {
			t.Fatalf("current %q, want %q", got.GetRoot(), want)
		}
		snap, err := qroutonv1.NewEventServiceClient(c).Snapshot(ctx, &qroutonv1.EventServiceSnapshotRequest{})
		if err != nil || snap.GetChrome().GetSlug() != slug || snap.GetSurfaces().GetSession() != slug {
			t.Fatalf("snapshot for %q has chrome %q, surfaces %q, error %v", slug, snap.GetChrome().GetSlug(), snap.GetSurfaces().GetSession(), err)
		}
	}
	show(a, "otter")
	show(b, "eel")
	check(a, "otter")
	check(b, "eel")
	check(desktop, "")
	if err := p.core.OpenSession(filepath.Join(root, "otter"), false); err != nil {
		t.Fatal(err)
	}
	check(desktop, "otter")
	check(b, "eel")
	if _, err := qroutonv1.NewSessionServiceClient(a).ShowDashboard(ctx, &qroutonv1.SessionServiceShowDashboardRequest{}); err != nil {
		t.Fatal(err)
	}
	check(a, "")
	check(desktop, "otter")
	check(b, "eel")
	adjust := func(c grpc.ClientConnInterface, want int) {
		t.Helper()
		got, err := qroutonv1.NewSettingsServiceClient(c).AdjustUIScale(ctx, &qroutonv1.SettingsServiceAdjustUIScaleRequest{Action: "in"})
		if err != nil || int(got.GetScale()) != want {
			t.Fatalf("scale %v, %v, want %d", got, err, want)
		}
	}
	adjust(a, config.UIScaleDefault+config.UIScaleStep)
	adjust(a, config.UIScaleDefault+2*config.UIScaleStep)
	adjust(b, config.UIScaleDefault+config.UIScaleStep)
	if _, err := qroutonv1.NewEventServiceClient(a).Snapshot(ctx, &qroutonv1.EventServiceSnapshotRequest{Session: text("eel")}); err != nil {
		t.Fatal(err)
	}
	check(a, "eel")
	old := p.core.Chrome.SnapshotFor("eel").Terminal
	if _, err := qroutonv1.NewSessionServiceClient(a).Reload(ctx, &qroutonv1.SessionServiceReloadRequest{Slug: "eel"}); err != nil {
		t.Fatal(err)
	}
	for _, c := range []grpc.ClientConnInterface{a, b} {
		// The chrome catches up with a new terminal a moment after Reload returns.
		for deadline := time.Now().Add(5 * time.Second); ; time.Sleep(time.Millisecond) {
			snap, err := qroutonv1.NewEventServiceClient(c).Snapshot(ctx, &qroutonv1.EventServiceSnapshotRequest{})
			if err != nil || snap.GetChrome().GetSlug() != "eel" {
				t.Fatalf("reload lost the viewer: %v, %v", snap, err)
			}
			if terminal := snap.GetChrome().GetTerminal(); terminal != "" && terminal != old {
				break
			}
			if time.Now().After(deadline) {
				t.Fatalf("reload kept %q: %v", old, snap)
			}
		}
	}
	if _, err := qroutonv1.NewSessionServiceClient(a).Unload(ctx, &qroutonv1.SessionServiceUnloadRequest{Slug: "eel"}); err != nil {
		t.Fatal(err)
	}
	check(a, "")
	check(b, "")
	check(desktop, "otter")
}

func TestViewFiltersLiveAndReplayedDetailsButKeepsTheWholeRail(t *testing.T) {
	h := NewHub()
	a, b := h.add(client{}), h.add(client{})
	first, _, _, _ := h.subscribeView(a, &qroutonv1.SubscribeRequest{Session: text("eel")})
	second, _, _, _ := h.subscribeView(b, &qroutonv1.SubscribeRequest{Session: text("otter")})
	h.AssemblyRequested("ticket", nil)
	after := (<-first.queue).GetSeq()
	<-second.queue
	rows := []status.SessionRow{{Slug: "eel"}, {Slug: "otter"}}
	for _, slug := range []string{"otter", "eel"} {
		h.WatchedChrome(slug, status.Fields{Slug: slug, Sessions: rows})
		h.WindowsOpened(core.Surfaces{Session: slug})
		h.AgentTree(slug, status.AgentTree{})
	}
	for sub, slug := range map[*subscriber]string{first: "eel", second: "otter"} {
		if len(sub.queue) != 3 {
			t.Fatalf("%s got %d events", slug, len(sub.queue))
		}
		chrome, tabs, tree := <-sub.queue, <-sub.queue, <-sub.queue
		if chrome.GetChrome().GetSlug() != slug || len(chrome.GetChrome().GetSessions()) != 2 || tabs.GetWindowsOpened().GetSession() != slug || tree.GetAgentTree().GetSlug() != slug {
			t.Fatalf("%s got %v, %v, %v", slug, chrome, tabs, tree)
		}
		_, missed, resync, _ := h.subscribeView(sub.client, &qroutonv1.SubscribeRequest{Session: &slug, AfterSeq: after})
		if resync != nil || len(missed) != 3 || !proto.Equal(missed[0], chrome) || !proto.Equal(missed[1], tabs) || !proto.Equal(missed[2], tree) {
			t.Fatalf("%s replayed %v, resync %v", slug, missed, resync)
		}
	}
}

func TestByteLimitEndsOnlyTheSlowStreamAndChargesHeldOutput(t *testing.T) {
	h := NewHub()
	slow, _, _, _ := h.subscribe(h.add(client{}), 0)
	fast, _, _, _ := h.subscribe(h.add(client{}), 0)
	for _, id := range []string{"one", "two"} {
		fast.attached[id] = &feed{sub: fast, id: id}
	}
	block := strings.Repeat("x", 1<<20)
	for range queueBytes / len(block) {
		h.AssemblyRequested(block, nil)
		if len(fast.queue) != 1 {
			t.Fatal("lost the fast subscriber")
		}
		event := <-fast.queue
		fast.queued.Add(-int64(proto.Size(event)))
	}
	if slow.reason != ErrSubscriberBehind || h.streamFor(fast.client) != fast || h.streamFor(slow.client) != nil {
		t.Fatal("byte limit failed to retire only the slow subscriber")
	}
	h.publish(output("one", 0, "a"))
	h.publish(output("one", 1, "b"))
	h.publish(output("two", 0, "c"))
	event, held, charge := mergeQueued(<-fast.queue, fast.queue)
	if string(event.GetTerminalOutput().GetData()) != "ab" || held == nil || fast.queued.Add(-charge) != int64(proto.Size(held)) {
		t.Fatalf("merged %v, held %v, bytes left %d", event, held, fast.queued.Load())
	}
}

func TestOnlyALiveViewerCanSilenceAChime(t *testing.T) {
	h := NewHub()
	r := NewRemote(h)
	defer r.close(core.ErrShuttingDown)
	watch := func(slug string) *subscriber {
		id := h.add(client{capabilities: []string{string(core.CapabilityWindow)}})
		sub, _, _, _ := h.subscribeView(id, &qroutonv1.SubscribeRequest{Session: &slug})
		return sub
	}
	here, away := watch("eel"), watch("otter")
	for _, leave := range []bool{false, true} {
		done := make(chan bool, 1)
		go func() { done <- r.FocusedOn(t.Context(), "eel", false) }()
		var req *qroutonv1.CapabilityRequest
		select {
		case event := <-here.queue:
			req = event.GetCapabilityRequest()
		case <-done:
			t.Fatal("no focus check reached the viewer")
		}
		if req.GetFocused() == nil || len(away.queue) != 0 {
			t.Fatal("asked the wrong client about focus")
		}
		if leave {
			h.mu.Lock()
			h.navigateLocked(here, "", "")
			h.mu.Unlock()
		}
		if err := r.answer(here.client, &qroutonv1.CapabilityServiceAnswerRequest{Id: req.GetId(), Focused: true}); err != nil {
			t.Fatal(err)
		}
		if got := <-done; got == leave {
			t.Fatalf("viewer left %v, silenced %v", leave, got)
		}
	}
	h.unsubscribe(away)
	if r.FocusedOn(t.Context(), "otter", true) {
		t.Fatal("a disconnected viewer silenced a chime")
	}
}

func TestSnapshotWatermarkCoversExactlyThePublishedChrome(t *testing.T) {
	h := NewHub()
	r := NewRemote(h)
	defer r.close(core.ErrShuttingDown)
	id := h.add(client{})
	ctx := metadata.NewIncomingContext(t.Context(), metadata.Pairs(ClientHeader, id))
	h.subscribeView(id, &qroutonv1.SubscribeRequest{Session: text("")})
	e := eventService{hub: h}
	h.WatchedChrome("", status.Fields{Identity: "1"})
	done := make(chan struct{})
	go func() {
		defer close(done)
		for i := 2; i <= 256; i++ {
			h.WatchedChrome("", status.Fields{Identity: strconv.Itoa(i)})
		}
	}()
	for range 256 {
		snap, err := e.Snapshot(ctx, &qroutonv1.EventServiceSnapshotRequest{})
		if err != nil || snap.GetChrome().GetIdentity() != strconv.FormatUint(snap.GetSeq(), 10) {
			t.Fatalf("seq %d covered %q, err %v", snap.GetSeq(), snap.GetChrome().GetIdentity(), err)
		}
	}
	<-done
}

func TestHelloCountsOnlyLiveWindows(t *testing.T) {
	h := NewHub()
	r := NewRemote(h)
	defer r.close(core.ErrShuttingDown)
	w := workbenchService{hub: h, clients: &h.clients}
	check := func(want uint32) {
		t.Helper()
		reply, err := w.Hello(t.Context(), &qroutonv1.HelloRequest{Protocol: ProtocolVersion})
		if err != nil || reply.GetWindowCount() != want {
			t.Fatalf("Hello counted %d windows, want %d, error %v", reply.GetWindowCount(), want, err)
		}
	}
	open := func(follow bool) *subscriber {
		id := h.add(client{capabilities: []string{string(core.CapabilityWindow)}})
		sub, _, _, _ := h.subscribeView(id, &qroutonv1.SubscribeRequest{Session: text(""), FollowHost: follow})
		return sub
	}
	check(0)
	first, second := open(true), open(true)
	check(2)
	h.unsubscribe(first)
	check(1)
	h.unsubscribe(second)
	check(0)
}
