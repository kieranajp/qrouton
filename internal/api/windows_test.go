package api

import (
	"slices"
	"testing"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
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
