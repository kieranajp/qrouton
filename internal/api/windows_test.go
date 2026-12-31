package api

import (
	"slices"
	"testing"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc/codes"
)

// Catches a line below one reaching a pane, or refused in a way a caller could
// only recognise by its text.
func TestDocumentLinesStartAtOne(t *testing.T) {
	b := serveBench(t, nil)
	const name = "notes.md"
	id := b.document(t, name, "one\ntwo")
	windows := qroutonv1.NewWindowServiceClient(hello(t, b.p))
	at := func(line int32) (string, error) {
		resp, err := windows.OpenDocument(t.Context(), &qroutonv1.WindowServiceOpenDocumentRequest{Session: benchSlug, Name: name, Line: &line})
		return resp.GetWindowId(), err
	}
	for _, line := range []int32{0, -1} {
		_, err := at(line)
		refusedWith(t, err, codes.InvalidArgument, "INVALID_LINE", ErrInvalidLine)
	}
	if got, err := at(2); err != nil || got != id {
		t.Fatalf("opening at line 2 = %q, %v, want the open tab %q", got, err, id)
	}
	content, err := windows.Content(t.Context(), &qroutonv1.WindowServiceContentRequest{WindowId: id})
	if err != nil || content.GetDocument().GetLine() != 2 || content.GetDocument().GetFocus() != 1 {
		t.Fatalf("the document is at %v, %v, want line 2 focused once", content, err)
	}
}

// Catches a call that names no session acting on whichever one is on screen.
func TestOpeningATabNeedsASession(t *testing.T) {
	b := serveBench(t, nil)
	b.document(t, "notes.md", "one")
	windows := qroutonv1.NewWindowServiceClient(hello(t, b.p))
	before := b.tabs(t)
	_, err := windows.OpenShell(t.Context(), &qroutonv1.WindowServiceOpenShellRequest{})
	refusedWith(t, err, codes.NotFound, "NOT_FOUND", core.ErrNotFound)
	_, err = windows.OpenDocument(t.Context(), &qroutonv1.WindowServiceOpenDocumentRequest{Name: "notes.md"})
	refusedWith(t, err, codes.NotFound, "NOT_FOUND", core.ErrNotFound)
	if after := b.tabs(t); !slices.Equal(after, before) {
		t.Fatalf("the refused calls left tabs %v, want %v", after, before)
	}
}

// Catches an expected refusal reaching a window as Unknown with no reason, so it
// cannot tell a pinned tab or a stale index from any other failure.
func TestEveryExpectedSessionRefusalArrivesWithItsReason(t *testing.T) {
	b := serveBench(t, nil)
	b.write(t, "sim.mov", "video")
	gallery, notes := b.gallery(t, "sim.mov"), b.document(t, "notes.md", "# plain")
	overview := b.p.core.Windows.Surfaces(benchSlug).Tabs[0]
	if !overview.Pinned {
		t.Fatalf("the session's first tab is %+v, want the pinned Overview", overview)
	}
	ctx, conn := t.Context(), hello(t, b.p)
	windows, sessions, reports := qroutonv1.NewWindowServiceClient(conn), qroutonv1.NewSessionServiceClient(conn), qroutonv1.NewBugReportServiceClient(conn)
	refusal := func(_ any, err error) error { return err }
	for _, tc := range []struct {
		name     string
		err      error
		code     codes.Code
		reason   string
		sentinel error
	}{
		{"closing the Overview tab", refusal(windows.Close(ctx, &qroutonv1.WindowServiceCloseRequest{WindowId: overview.ID})),
			codes.FailedPrecondition, "OVERVIEW_WINDOW_PINNED", core.ErrOverviewWindowPinned},
		{"focusing past the gallery's end", refusal(windows.FocusAsset(ctx, &qroutonv1.WindowServiceFocusAssetRequest{Session: benchSlug, WindowId: gallery, Index: 2})),
			codes.OutOfRange, "ASSET_INDEX", core.ErrAssetIndex},
		{"focusing an asset of a plain document", refusal(windows.FocusAsset(ctx, &qroutonv1.WindowServiceFocusAssetRequest{Session: benchSlug, WindowId: notes, Index: 1})),
			codes.FailedPrecondition, "NOT_ASSET_GALLERY", core.ErrNotAssetGallery},
		{"answering a plain document", refusal(windows.SaveAnswers(ctx, &qroutonv1.WindowServiceSaveAnswersRequest{WindowId: notes, Text: "answer"})),
			codes.FailedPrecondition, "NOT_ANSWERABLE", core.ErrNotAnswerable},
		{"revealing a path outside the session", refusal(sessions.RevealPath(ctx, &qroutonv1.SessionServiceRevealPathRequest{Slug: benchSlug, Path: "/"})),
			codes.InvalidArgument, "PATH_OUTSIDE_SESSION", core.ErrPathOutsideSession},
		{"loading a bug report of no session", refusal(reports.Load(ctx, &qroutonv1.BugReportServiceLoadRequest{Slug: "kraken", RequestId: "r"})),
			codes.FailedPrecondition, "NO_SESSION", core.ErrNoSession},
	} {
		t.Run(tc.name, func(t *testing.T) { refusedWith(t, tc.err, tc.code, tc.reason, tc.sentinel) })
	}
}

// Catches a reply that fails the wire because the file a tab shows is not
// UTF-8, which would leave its pane unable to load.
func TestAFileThatIsNotUTF8StillLoads(t *testing.T) {
	b := serveBench(t, nil)
	id := b.document(t, "notes.md", "# fine")
	windows := qroutonv1.NewWindowServiceClient(hello(t, b.p))
	b.write(t, "notes.md", "# bad \xff")
	eventually(t, "the tab to read the file again", func() bool {
		resp, err := windows.Content(t.Context(), &qroutonv1.WindowServiceContentRequest{WindowId: id})
		if err != nil {
			t.Fatal(err)
		}
		return resp.GetDocument().GetText() == "# bad \ufffd"
	})
}

// Catches a click on one window's thumbnail moving the tab another window shows.
func TestAThumbnailClickSelectsOnlyInItsOwnWindow(t *testing.T) {
	b := serveBench(t, nil)
	b.write(t, "shot.png", "image")
	gallery := b.gallery(t, "shot.png")
	slug := benchSlug
	clicked, other := watch(t, b.p, &slug), watch(t, b.p, &slug)
	selected := func(w window) string {
		t.Helper()
		resp, err := qroutonv1.NewWindowServiceClient(w).Surfaces(t.Context(), &qroutonv1.WindowServiceSurfacesRequest{Session: slug})
		if err != nil {
			t.Fatal(err)
		}
		return resp.GetSurfaces().GetSelected()
	}
	before, shared := selected(other), b.p.core.Windows.Surfaces(slug).Selected
	if before == gallery || shared == gallery {
		t.Fatal("the gallery is already selected, so a click proves nothing")
	}
	if _, err := qroutonv1.NewWindowServiceClient(clicked).FocusAsset(t.Context(), &qroutonv1.WindowServiceFocusAssetRequest{Session: slug, WindowId: gallery, Index: 1}); err != nil {
		t.Fatal(err)
	}
	if got := selected(clicked); got != gallery {
		t.Fatalf("the clicked window selected %q, want the gallery", got)
	}
	if got := selected(other); got != before {
		t.Fatalf("the click moved the other window to %q", got)
	}
	if got := b.p.core.Windows.Surfaces(slug).Selected; got != shared {
		t.Fatalf("the click moved the shared selection to %q", got)
	}
}

// Catches a tab click that stops the agent ever choosing another tab in that
// session, or a user's click losing to an older choice.
func TestTheAgentAndTheUserEachMoveTheTabStripInTurn(t *testing.T) {
	b := serveBench(t, nil)
	first, second := b.document(t, "one.md", "one"), b.document(t, "two.md", "two")
	slug := benchSlug
	w := watch(t, b.p, &slug)
	windows := qroutonv1.NewWindowServiceClient(w)
	shows := func(id string) {
		t.Helper()
		w.until(t, id+" to be selected", func(e *qroutonv1.Event) bool { return e.GetWindowsOpened().GetSelected() == id })
	}
	click := func(id string) {
		t.Helper()
		if _, err := windows.Select(t.Context(), &qroutonv1.WindowServiceSelectRequest{Session: slug, WindowId: id}); err != nil {
			t.Fatal(err)
		}
		shows(id)
	}
	click(first)
	chosen := b.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Label: "three", Content: "three", Select: true})
	shows(chosen)
	click(second)
	if err := b.agent(t).Close(t.Context(), chosen); err != nil {
		t.Fatal(err)
	}
	last := w.until(t, "the tab to close", func(e *qroutonv1.Event) bool {
		tabs := e.GetWindowsOpened()
		return tabs != nil && !hasTab(tabs, chosen)
	}).GetWindowsOpened()
	if last.GetSelected() != second {
		t.Fatalf("closing the agent's tab moved the user from %q to %q", second, last.GetSelected())
	}
}
