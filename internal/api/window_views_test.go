package api

import (
	"os"
	"path/filepath"
	"testing"

	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
)

type documentLauncher struct{ fakeLauncher }

func (*documentLauncher) SignInCommand(string, config.RunnerProfile) ([]string, error) {
	return []string{"/bin/cat"}, nil
}

func (*documentLauncher) Document(_, name string, _ int) (workbench.WindowOptions, error) {
	return workbench.WindowOptions{Kind: workbench.KindDocument, Source: name, Label: name,
		Format: workbench.FormatMarkdown, Content: "one\ntwo\nthree"}, nil
}

func TestViewsShareTabsAndChooseTheirOwnDocumentAndLine(t *testing.T) {
	root := t.TempDir()
	slug := "octopus"
	dir := filepath.Join(root, slug)
	if err := os.Mkdir(dir, 0700); err != nil {
		t.Fatal(err)
	}
	if err := session.WriteManifest(dir, session.Manifest{Slug: slug, Mode: session.ModeAssistant}); err != nil {
		t.Fatal(err)
	}
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Remove(socket) })
	p, err := Start(core.Options{Root: root, Config: &config.Config{Root: root}, Launcher: &documentLauncher{}}, socket, "test-build")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(p.Close)
	if err := p.core.OpenSession(dir, false); err != nil {
		t.Fatal(err)
	}
	ctx := t.Context()
	view := func() (qroutonv1.WindowServiceClient, qroutonv1.ProfileServiceClient) {
		t.Helper()
		conn := hello(t, p)
		stream, err := qroutonv1.NewEventServiceClient(conn).Subscribe(ctx, &qroutonv1.SubscribeRequest{Session: &slug})
		if err != nil {
			t.Fatal(err)
		}
		if _, err := stream.Header(); err != nil {
			t.Fatal(err)
		}
		return qroutonv1.NewWindowServiceClient(conn), qroutonv1.NewProfileServiceClient(conn)
	}
	a, profiles := view()
	b, _ := view()
	open := func(w qroutonv1.WindowServiceClient, name string, line int32) string {
		t.Helper()
		resp, err := w.OpenDocument(ctx, &qroutonv1.WindowServiceOpenDocumentRequest{Session: slug, Name: name, Line: &line})
		if err != nil {
			t.Fatal(err)
		}
		return resp.GetWindowId()
	}
	selected := func(w qroutonv1.WindowServiceClient) string {
		t.Helper()
		resp, err := w.Surfaces(ctx, &qroutonv1.WindowServiceSurfacesRequest{Session: slug})
		if err != nil {
			t.Fatal(err)
		}
		return resp.GetSurfaces().GetSelected()
	}
	content := func(w qroutonv1.WindowServiceClient, id string) *qroutonv1.Document {
		t.Helper()
		resp, err := w.Content(ctx, &qroutonv1.WindowServiceContentRequest{WindowId: id})
		if err != nil {
			t.Fatal(err)
		}
		return resp.GetDocument()
	}
	const name = "notes.md"
	legacy := p.core.Windows.Surfaces(slug).Selected
	first := open(a, name, 1)
	second := open(b, "draft.md", 2)
	if selected(a) != first || selected(b) != second {
		t.Fatal("opening the second tab moved the first client")
	}
	if at := open(b, name, 3); at != first || selected(b) != first {
		t.Fatalf("opening an existing tab returned %q", at)
	}
	if got := open(a, name, 1); got != first {
		t.Fatalf("opening twice selected %s, want %s", got, first)
	}
	if left, right := content(a, first), content(b, first); left.GetLine() != 1 || left.GetFocus() != 2 || right.GetLine() != 3 || right.GetFocus() != 1 {
		t.Fatalf("clients looking at one document got %v and %v", left, right)
	}
	if _, err := a.Select(ctx, &qroutonv1.WindowServiceSelectRequest{Session: slug, WindowId: second}); err != nil {
		t.Fatal(err)
	}
	if selected(a) != second || selected(b) != first || p.core.Windows.Surfaces(slug).Selected != legacy {
		t.Fatal("Select moved another client")
	}
	if _, err := a.Close(ctx, &qroutonv1.WindowServiceCloseRequest{WindowId: second}); err != nil {
		t.Fatal(err)
	}
	if selected(a) == second || selected(b) != first {
		t.Fatal("closing a tab left a stale selection or moved the other client")
	}
	const folder = "thoughts/assets/retry"
	if err := os.MkdirAll(filepath.Join(dir, folder), 0700); err != nil {
		t.Fatal(err)
	}
	var opened string
	for _, picture := range []string{"02.png", "01.png"} {
		if err := os.WriteFile(filepath.Join(dir, folder, picture), []byte("picture"), 0600); err != nil {
			t.Fatal(err)
		}
		gallery, err := a.OpenGallery(ctx, &qroutonv1.WindowServiceOpenGalleryRequest{Session: slug, Folder: folder})
		if err != nil {
			t.Fatal(err)
		}
		if selected(a) != gallery.GetWindowId() || selected(b) != first || p.core.Windows.Surfaces(slug).Selected != legacy {
			t.Fatal("opening a gallery did not select it for the caller alone")
		}
		opened = gallery.GetWindowId()
	}
	// Catches a refreshed gallery throwing out the other windows that show it.
	if err := p.core.Windows.Select(slug, opened); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, folder, "03.png"), []byte("picture"), 0600); err != nil {
		t.Fatal(err)
	}
	for _, w := range []qroutonv1.WindowServiceClient{b, a} {
		if _, err := w.Select(ctx, &qroutonv1.WindowServiceSelectRequest{Session: slug, WindowId: opened}); err != nil {
			t.Fatal(err)
		}
	}
	gallery, err := a.OpenGallery(ctx, &qroutonv1.WindowServiceOpenGalleryRequest{Session: slug, Folder: folder})
	if err != nil {
		t.Fatal(err)
	}
	fresh := gallery.GetWindowId()
	if fresh == opened || selected(a) != fresh || selected(b) != fresh || p.core.Windows.Surfaces(slug).Selected != fresh {
		t.Fatalf("after %s replaced %s, the windows show %s, %s and %s", fresh, opened, selected(a), selected(b), p.core.Windows.Surfaces(slug).Selected)
	}
	legacy = fresh
	if _, err := b.Select(ctx, &qroutonv1.WindowServiceSelectRequest{Session: slug, WindowId: first}); err != nil {
		t.Fatal(err)
	}
	_, err = a.OpenGallery(ctx, &qroutonv1.WindowServiceOpenGalleryRequest{Session: slug, Folder: "thoughts/shared"})
	if status.Code(err) != codes.NotFound {
		t.Fatalf("a folder that is no gallery failed with %v", err)
	}
	login, err := profiles.SignIn(ctx, &qroutonv1.ProfileServiceSignInRequest{Session: &slug, Runner: "claude"})
	if err != nil {
		t.Fatal(err)
	}
	if selected(a) != login.GetWindowId() || selected(b) != first || p.core.Windows.Surfaces(slug).Selected != legacy {
		t.Fatal("signing in did not select the login tab for the caller alone")
	}
}

func TestAReplayedTabListCannotForgetTheChoiceMadeAfterIt(t *testing.T) {
	h := NewHub()
	id := h.add(client{})
	ctx := metadata.NewIncomingContext(t.Context(), metadata.Pairs(ClientHeader, id))
	slug := "walrus"
	sub, _, _, _ := h.subscribeView(id, &qroutonv1.SubscribeRequest{Session: &slug})
	publish := func(tabs *qroutonv1.Surfaces) {
		h.publish(&qroutonv1.Event{Payload: &qroutonv1.Event_WindowsOpened{WindowsOpened: tabs}})
	}
	earlier := &qroutonv1.Surfaces{Session: slug, Selected: "one", Tabs: []*qroutonv1.Tab{{Id: "one"}}}
	current := &qroutonv1.Surfaces{Session: slug, Selected: "one", Tabs: []*qroutonv1.Tab{{Id: "one"}, {Id: "two"}}}
	h.AssemblyRequested("seen", nil)
	seen := (<-sub.queue).GetSeq()
	publish(earlier)
	publish(current)
	if err := h.selectTab(ctx, slug, "two"); err != nil {
		t.Fatal(err)
	}
	h.unsubscribe(sub)
	if got := h.projectTabs(ctx, current, 0).GetSelected(); got != "two" {
		t.Fatalf("while reconnecting, selected %q", got)
	}
	_, replay, _, _ := h.subscribeView(id, &qroutonv1.SubscribeRequest{Session: &slug, AfterSeq: seen})
	if len(replay) != 2 || replay[0].GetWindowsOpened().GetSelected() != "one" || replay[1].GetWindowsOpened().GetSelected() != "two" {
		t.Fatalf("replayed %v", replay)
	}
	publish(earlier)
	if err := h.selectTab(ctx, slug, "two"); err == nil {
		t.Fatal("selected a closed tab")
	}
	if got := h.projectTabs(ctx, current, 0).GetSelected(); got != "one" {
		t.Fatalf("kept closed tab %q selected", got)
	}
}
