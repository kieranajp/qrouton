package api

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"testing/synctest"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
	"google.golang.org/grpc/metadata"
)

func viewWorkbench(t *testing.T, cfg config.Config, slugs ...string) *InProcess {
	t.Helper()
	cfg.Root = t.TempDir()
	for _, slug := range slugs {
		dir := filepath.Join(cfg.Root, slug)
		if err := os.Mkdir(dir, 0o700); err != nil {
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
	p, err := Start(core.Options{Root: cfg.Root, Config: &cfg, Launcher: &documentLauncher{}}, socket, "test")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(p.Close)
	return p
}

// view is a client whose stream can drop and come back under the same id.
type view struct {
	conn grpc.ClientConnInterface
	id   string
	hub  *Hub
	drop context.CancelFunc
}

func openView(t *testing.T, p *InProcess, slug string, follow bool) *view {
	t.Helper()
	v := &view{conn: hello(t, p), hub: p.remote.hub}
	v.id = clientOf(t, v.conn)
	v.resume(t, &slug, follow)
	return v
}

func (v *view) resume(t *testing.T, slug *string, follow bool) {
	t.Helper()
	ctx, cancel := context.WithCancel(t.Context())
	v.drop = cancel
	stream, err := qroutonv1.NewEventServiceClient(v.conn).Subscribe(ctx, &qroutonv1.SubscribeRequest{Session: slug, FollowHost: follow})
	if err != nil {
		t.Fatal(err)
	}
	if header, err := stream.Header(); err != nil || header == nil {
		t.Fatalf("subscribe = %v, %v", header, err)
	}
}

func (v *view) disconnect(t *testing.T) {
	t.Helper()
	v.drop()
	for deadline := time.Now().Add(5 * time.Second); v.hub.streamFor(v.id) != nil; time.Sleep(time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatal("the stream never ended")
		}
	}
}

func (v *view) show(t *testing.T, slug string) {
	t.Helper()
	if _, err := qroutonv1.NewSessionServiceClient(v.conn).Show(t.Context(), &qroutonv1.SessionServiceShowRequest{Slug: slug}); err != nil {
		t.Fatal(err)
	}
}

func (v *view) at(t *testing.T) string {
	t.Helper()
	resp, err := qroutonv1.NewWorkbenchServiceClient(v.conn).CurrentSession(t.Context(), &qroutonv1.WorkbenchServiceCurrentSessionRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if len(resp.GetRoot()) == 0 {
		return ""
	}
	return filepath.Base(string(resp.GetRoot()))
}

// Catches a client whose place is forgotten with its stream, so a call made
// while it reconnects lands on the dashboard and a session it opens is lost.
func TestAReconnectingClientKeepsItsPlace(t *testing.T) {
	t.Parallel()
	p := viewWorkbench(t, config.Config{}, "otter", "eel")
	host, v := openView(t, p, "", true), openView(t, p, "", false)
	v.show(t, "otter")
	v.disconnect(t)
	if got := v.at(t); got != "otter" {
		t.Fatalf("while reconnecting it is at %q, want otter", got)
	}
	v.resume(t, nil, false)
	if got := v.at(t); got != "otter" {
		t.Fatalf("it came back at %q, want otter", got)
	}
	v.disconnect(t)
	v.show(t, "eel")
	stale := "otter"
	v.resume(t, &stale, false)
	if got := v.at(t); got != "eel" {
		t.Fatalf("it came back at %q, want the session it opened while away", got)
	}
	v.disconnect(t)
	if err := p.core.Sessions.Unload("eel"); err != nil {
		t.Fatal(err)
	}
	if got := host.at(t); got != "" {
		t.Fatalf("another client's navigation moved the host's window to %q", got)
	}
	host.show(t, "eel")
	if got := v.at(t); got != "" {
		t.Fatalf("its session was unloaded while it was away, yet a new one put it at %q", got)
	}
}

// Catches a sign-in that opens its tab, fails because the client is between
// streams, and opens a second when the user tries again.
func TestASignInBetweenStreamsOpensOneSelectedTab(t *testing.T) {
	t.Parallel()
	p := viewWorkbench(t, config.Config{}, "otter")
	v := openView(t, p, "", false)
	v.show(t, "otter")
	v.disconnect(t)
	before := len(p.core.Windows.Surfaces("otter").Tabs)
	login, err := qroutonv1.NewProfileServiceClient(v.conn).SignIn(t.Context(), &qroutonv1.ProfileServiceSignInRequest{Runner: "claude"})
	if err != nil {
		t.Fatalf("signing in between streams = %v", err)
	}
	v.resume(t, nil, false)
	snap, err := qroutonv1.NewEventServiceClient(v.conn).Snapshot(t.Context(), &qroutonv1.EventServiceSnapshotRequest{})
	if err != nil || snap.GetSurfaces().GetSelected() != login.GetWindowId() || len(snap.GetSurfaces().GetTabs()) != before+1 {
		t.Fatalf("after the sign-in the client sees %v, %v, want %s selected", snap.GetSurfaces(), err, login.GetWindowId())
	}
}

// Catches a view's first zoom jumping to the default scale and on from there,
// where its page opened at the configured one.
func TestAViewsFirstZoomStartsFromTheConfiguredScale(t *testing.T) {
	t.Parallel()
	p := viewWorkbench(t, config.Config{UIScale: 150})
	openView(t, p, "", true)
	v := openView(t, p, "", false)
	got, err := qroutonv1.NewSettingsServiceClient(v.conn).AdjustUIScale(t.Context(), &qroutonv1.SettingsServiceAdjustUIScaleRequest{Action: "out"})
	if err != nil || int(got.GetScale()) != 150-config.UIScaleStep {
		t.Fatalf("first zoom out = %v, %v, want %d", got, err, 150-config.UIScaleStep)
	}
}

// Catches host launches navigating nobody once the window that followed them
// has gone, or a short break costing that window its place.
func TestFollowingTheHostOutlivesABreakAndPassesOnAtExpiry(t *testing.T) {
	t.Parallel()
	synctest.Test(t, func(t *testing.T) {
		h := NewHub()
		r := NewRemote(h)
		defer r.close(core.ErrShuttingDown)
		join := func(id string, follow bool) *subscriber {
			sub, _, _, _ := h.subscribeView(id, &qroutonv1.SubscribeRequest{Session: text(""), FollowHost: follow})
			return sub
		}
		first, second, bystander := h.add(client{}), h.add(client{}), h.add(client{})
		leaving := join(first, true)
		waiting, apart := join(second, true), join(bystander, false)
		h.unsubscribe(leaving)
		waiting = join(second, true)
		r.SessionShown("/work/otter")
		if waiting.slug != "" || apart.slug != "" {
			t.Fatal("a launch during the break moved another window")
		}
		time.Sleep(clientGrace - time.Second)
		synctest.Wait()
		if back := join(first, true); back.slug != "otter" {
			t.Fatalf("the returning window is at %q, want the session launched while it was away", back.slug)
		}
		h.unsubscribe(h.streamFor(first))
		time.Sleep(clientGrace)
		synctest.Wait()
		r.SessionShown("/work/eel")
		if waiting.slug != "eel" || apart.slug != "" {
			t.Fatalf("after the follower expired a launch left the next window at %q and moved the bystander to %q", waiting.slug, apart.slug)
		}
	})
}

// Catches a window that takes over following while the host still counts the
// departed window's session as its own: unloading that one would empty it.
func TestAWindowThatTakesOverTheHostKeepsItsOwnSession(t *testing.T) {
	t.Parallel()
	p := viewWorkbench(t, config.Config{}, "otter", "eel")
	leaving, next := openView(t, p, "", true), openView(t, p, "", true)
	leaving.show(t, "otter")
	next.show(t, "eel")
	if _, err := qroutonv1.NewEventServiceClient(leaving.conn).Snapshot(t.Context(), &qroutonv1.EventServiceSnapshotRequest{Session: text("otter")}); err != nil {
		t.Fatal(err)
	}
	p.remote.hub.adopting.Wait()
	if got := p.core.Sessions.Current().Slug(); got != "eel" {
		t.Fatalf("the host is on %q, want the new follower's session", got)
	}
	if err := p.core.Sessions.Unload("otter"); err != nil {
		t.Fatal(err)
	}
	if got := next.at(t); got != "eel" {
		t.Fatalf("unloading the old window's session moved the new follower to %q", got)
	}
}

// Catches a window that comes back to find nobody following the host being
// moved to the host's session instead of keeping its own.
func TestAWindowThatReturnsToFollowKeepsItsOwnSession(t *testing.T) {
	t.Parallel()
	p := viewWorkbench(t, config.Config{}, "otter", "eel")
	leaving, next := openView(t, p, "", true), openView(t, p, "", true)
	leaving.show(t, "otter")
	next.show(t, "eel")
	next.disconnect(t)
	if _, err := qroutonv1.NewEventServiceClient(leaving.conn).Snapshot(t.Context(), &qroutonv1.EventServiceSnapshotRequest{Session: text("otter")}); err != nil {
		t.Fatal(err)
	}
	next.resume(t, text("eel"), true)
	p.remote.hub.adopting.Wait()
	if at, host := next.at(t), p.core.Sessions.Current().Slug(); at != "eel" || host != "eel" {
		t.Fatalf("the window came back at %q with the host on %q, want eel for both", at, host)
	}
}

// Catches a focus check that outlives the core it asks for, or one that
// returns while it still waits on another client.
func TestAFocusCheckEndsWithItsContextAndLeavesNothingWaiting(t *testing.T) {
	t.Parallel()
	synctest.Test(t, func(t *testing.T) {
		h := NewHub()
		r := NewRemote(h)
		defer r.close(core.ErrShuttingDown)
		watch := func() *subscriber {
			sub, _, _, _ := h.subscribeView(h.add(client{capabilities: []string{string(core.CapabilityWindow)}}), &qroutonv1.SubscribeRequest{Session: text("eel")})
			return sub
		}
		silent, focused := watch(), watch()
		ctx, cancel := context.WithCancel(t.Context())
		started := time.Now()
		done := make(chan bool, 1)
		go func() { done <- r.FocusedOn(ctx, "eel", false) }()
		synctest.Wait()
		cancel()
		if <-done || time.Since(started) != 0 {
			t.Fatalf("a cancelled check answered after %v", time.Since(started))
		}
		<-focused.queue
		for range 20 {
			go func() { done <- r.FocusedOn(t.Context(), "eel", false) }()
			request := (<-focused.queue).GetCapabilityRequest()
			if err := r.answer(focused.client, &qroutonv1.CapabilityServiceAnswerRequest{Id: request.GetId(), Focused: true}); err != nil {
				t.Fatal(err)
			}
			if !<-done {
				t.Fatal("the focused window was not heard")
			}
			h.mu.Lock()
			waiting := len(silent.pending)
			h.mu.Unlock()
			if waiting != 0 {
				t.Fatal("the check returned while it still waited on the silent client")
			}
		}
	})
}

// Catches the page's own choice of tab hiding every later choice the agent
// makes, and a tab closing elsewhere passing for a choice.
func TestTheNewestTabChoiceWinsWhoeverMadeIt(t *testing.T) {
	t.Parallel()
	h := NewHub()
	id := h.add(client{})
	ctx := metadata.NewIncomingContext(t.Context(), metadata.Pairs(ClientHeader, id))
	sub, _, _, _ := h.subscribeView(id, &qroutonv1.SubscribeRequest{Session: text("walrus")})
	publish := func(selected string, choice uint64, tabs ...string) {
		shared := &qroutonv1.Surfaces{Session: "walrus", Selected: selected}
		for _, tab := range tabs {
			shared.Tabs = append(shared.Tabs, &qroutonv1.Tab{Id: tab})
		}
		h.publishItem(backlogged{event: &qroutonv1.Event{Payload: &qroutonv1.Event_WindowsOpened{WindowsOpened: shared}}, choice: choice})
	}
	sees := func(want, why string) {
		t.Helper()
		if got := (<-sub.queue).GetWindowsOpened().GetSelected(); got != want {
			t.Fatalf("%s: the client was sent %q, want %q", why, got, want)
		}
	}
	click := func(tab string) {
		t.Helper()
		if err := h.selectTab(ctx, "walrus", tab); err != nil {
			t.Fatal(err)
		}
	}
	publish("one", 1, "one", "two", "three")
	sees("one", "the agent's first tab")
	click("two")
	sees("two", "a click")
	publish("one", 1, "one", "two", "three", "four")
	sees("two", "another tab opening")
	publish("one", 2, "one", "two", "three", "four")
	sees("one", "the agent choosing the tab it already had")
	click("three")
	sees("three", "a second click")
	publish("two", 2, "two", "three", "four")
	sees("three", "the agent's tab closing")
	if err := h.selectTab(ctx, "walrus", "one"); !errors.Is(err, core.ErrNotFound) {
		t.Fatalf("choosing a closed tab = %v", err)
	}
}
