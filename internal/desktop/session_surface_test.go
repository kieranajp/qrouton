package desktop

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/genproto/googleapis/rpc/errdetails"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

const switchConversation = "b8aaffa4-120a-4a6d-bf40-cc703dc147b8"

// switchWorkbench is a served claude session on profile a, with an empty
// profile b beside it, whose supervisor runs argv.
func switchWorkbench(t *testing.T, argv ...string) (*adapterWorkbench, map[string]string) {
	t.Helper()
	opts, boot := testOptions(t)
	boot.argv = argv
	profiles := map[string]string{"a": t.TempDir(), "b": t.TempDir()}
	opts.Config = &config.Config{Root: opts.Root, Profiles: map[string][]config.RunnerProfile{
		"claude": {{ID: "a", Label: "a", Dir: profiles["a"]}, {ID: "b", Label: "b", Dir: profiles["b"]}},
	}}
	if err := session.UpdateManifest(opts.SessionRoot, func(m session.Manifest) (session.Manifest, error) {
		m.Runner, m.Profile = "claude", "a"
		return m, nil
	}); err != nil {
		t.Fatal(err)
	}
	r := newFakeRenderer()
	kernel := testWorkbench(t, r, &opts)
	in := translate(t, kernel, &opts, r)
	if err := kernel.OpenSession(opts.SessionRoot, false); err != nil {
		t.Fatal(err)
	}
	return &adapterWorkbench{kernel: kernel, in: in, r: r, boot: boot, opts: opts}, profiles
}

// Catches a refusal that loses its text crossing the wire: the rail matches
// NO_CONVERSATION_REFUSAL inside the message to tell the user to say something first.
func TestASwitchProfileWithNoRecordedConversationReachesThePageWithItsRefusal(t *testing.T) {
	a, _ := switchWorkbench(t, "/bin/cat")
	err := (&Sessions{sessions: a.in.sessions}).SwitchProfile(a.slug(), "b")
	if err == nil || !strings.Contains(err.Error(), core.ErrNoConversation.Error()) || !errors.Is(err, core.ErrNoConversation) {
		t.Fatalf("a switch with nothing recorded = %v, want the no-conversation refusal", err)
	}
}

// Catches a Close that stops the core under a switch still draining its agent,
// which leaves the manifest naming one profile and the record another.
func TestCloseDuringASwitchProfileDrainWaitsForTheSwitch(t *testing.T) {
	signalled := filepath.Join(t.TempDir(), "signalled")
	a, profiles := switchWorkbench(t, "/bin/sh", "-c",
		`trap 'echo signalled > "$0"' HUP TERM; echo ready > "$0"; while :; do sleep 0.05; done`, signalled)
	transcript := filepath.Join(profiles["a"], "projects", "-octopus", switchConversation+".jsonl")
	if err := os.MkdirAll(filepath.Dir(transcript), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(transcript, []byte("root\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := session.RecordConversation(a.opts.SessionRoot, session.Conversation{ID: switchConversation, Transcript: transcript}); err != nil {
		t.Fatal(err)
	}
	if err := a.kernel.Term.Attach(a.conversation(t), &core.Size{Cols: 80, Rows: 24}, nil, discard); err != nil {
		t.Fatal(err)
	}
	markedFile(t, signalled, "ready")

	switched := make(chan error, 1)
	go func() { switched <- (&Sessions{sessions: a.in.sessions}).SwitchProfile(a.slug(), "b") }()
	markedFile(t, signalled, "signalled")
	a.in.Close()

	if agents, _ := a.boot.counts(); agents != 2 {
		t.Fatalf("Close returned with %d supervisors asked for, want the switch's replacement too", agents)
	}
	m, err := session.Load(a.opts.SessionRoot)
	if err != nil {
		t.Fatal(err)
	}
	record, ok := session.ReadConversation(a.opts.SessionRoot)
	if m.Profile != "b" || !ok || !strings.HasPrefix(record.Transcript, profiles["b"]+string(filepath.Separator)) {
		t.Fatalf("after Close the manifest names %q and the record %q", m.Profile, record.Transcript)
	}
	select {
	case <-switched:
	case <-time.After(waitCeiling):
		t.Fatal("the page's switch call never returned")
	}
}

// Catches a gallery read that loses or repeats bytes where one read of at most a
// megabyte ends and the next begins, which a long video range crosses.
func TestARangeRequestAcrossAReadBoundaryOfAGalleryVideoReturnsItsBytes(t *testing.T) {
	a := newAdapterWorkbench(t)
	video := make([]byte, 3<<19)
	for i := range video {
		video[i] = byte(i * 7 >> 3)
	}
	if err := os.WriteFile(filepath.Join(a.opts.SessionRoot, "sim.mov"), video, 0o644); err != nil {
		t.Fatal(err)
	}
	id := a.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets,
		Assets: []workbench.AssetRef{{Source: "sim.mov"}}})
	doc, err := a.kernel.Windows.Content(id)
	if err != nil || len(doc.Assets) != 1 {
		t.Fatalf("the gallery holds %+v, %v", doc.Assets, err)
	}
	_, galleries := coreAssets(func() *inProcess { return a.in })
	handler := galleryAsset(galleries)

	from, to := 100, 1<<20+200
	request := httptest.NewRequest(http.MethodGet, doc.Assets[0].URL, nil)
	request.Header.Set("Range", fmt.Sprintf("bytes=%d-%d", from, to))
	response := httptest.NewRecorder()
	handler.ServeHTTP(response, request)
	if response.Code != http.StatusPartialContent || response.Body.String() != string(video[from:to+1]) ||
		response.Header().Get(contentTypeHeader) != "video/quicktime" {
		t.Fatalf("range = %d %v, %d bytes", response.Code, response.Header(), response.Body.Len())
	}

	response = httptest.NewRecorder()
	handler.ServeHTTP(response, httptest.NewRequest(http.MethodGet, doc.Assets[0].URL, nil))
	if response.Code != http.StatusOK || response.Body.String() != string(video) {
		t.Fatalf("the whole video = %d, %d of %d bytes", response.Code, response.Body.Len(), len(video))
	}

	response = httptest.NewRecorder()
	handler.ServeHTTP(response, httptest.NewRequest(http.MethodGet, galleryAssetPath+"notatoken/1", nil))
	if response.Code != http.StatusNotFound {
		t.Fatalf("a token no gallery holds = %d, want 404", response.Code)
	}
}

// Catches a response that joins two files when the one it serves is replaced
// between reads, as an agent regenerating a capture does.
func TestAGalleryVideoReplacedMidReadEndsTheReadRatherThanSplicing(t *testing.T) {
	a := newAdapterWorkbench(t)
	path := filepath.Join(a.opts.SessionRoot, "sim.mov")
	if err := os.WriteFile(path, make([]byte, 3<<19), 0o644); err != nil {
		t.Fatal(err)
	}
	id := a.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets,
		Assets: []workbench.AssetRef{{Source: "sim.mov"}}})
	doc, err := a.kernel.Windows.Content(id)
	if err != nil || len(doc.Assets) != 1 {
		t.Fatalf("the gallery holds %+v, %v", doc.Assets, err)
	}
	token := strings.Split(strings.TrimPrefix(doc.Assets[0].URL, galleryAssetPath), "/")[0]
	_, galleries := coreAssets(func() *inProcess { return a.in })
	opened, err := galleries(t.Context(), token, 1)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := io.ReadFull(opened.content, make([]byte, 1<<20)); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path+".new", []byte(strings.Repeat("x", 3<<19+1)), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(path+".new", path); err != nil {
		t.Fatal(err)
	}
	if _, err := io.ReadAll(opened.content); err == nil || !strings.Contains(err.Error(), api.ErrAssetChanged.Error()) {
		t.Fatalf("reading on after the file was replaced = %v, want the read refused", err)
	}
}

// Catches a splice that size and modification time cannot see: a different
// file renamed over the path with both copied from the one being served.
func TestAGalleryVideoSwappedForATwinMidReadEndsTheReadRatherThanSplicing(t *testing.T) {
	a := newAdapterWorkbench(t)
	path := filepath.Join(a.opts.SessionRoot, "sim.mov")
	if err := os.WriteFile(path, make([]byte, 3<<19), 0o644); err != nil {
		t.Fatal(err)
	}
	id := a.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets,
		Assets: []workbench.AssetRef{{Source: "sim.mov"}}})
	doc, err := a.kernel.Windows.Content(id)
	if err != nil || len(doc.Assets) != 1 {
		t.Fatalf("the gallery holds %+v, %v", doc.Assets, err)
	}
	token := strings.Split(strings.TrimPrefix(doc.Assets[0].URL, galleryAssetPath), "/")[0]
	_, galleries := coreAssets(func() *inProcess { return a.in })
	opened, err := galleries(t.Context(), token, 1)
	if err != nil {
		t.Fatal(err)
	}
	if _, err := io.ReadFull(opened.content, make([]byte, 1<<20)); err != nil {
		t.Fatal(err)
	}
	original, err := os.Stat(path)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path+".new", bytes.Repeat([]byte("x"), 3<<19), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(path+".new", original.ModTime(), original.ModTime()); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(path+".new", path); err != nil {
		t.Fatal(err)
	}
	rest, err := io.ReadAll(opened.content)
	if !errors.Is(err, api.ErrAssetChanged) {
		t.Fatalf("reading on after a twin replaced the file = %v with %d bytes, want the read refused", err, len(rest))
	}
}

// Catches a reply that fails the wire because the file a tab shows is not
// UTF-8, which would leave its pane unable to load.
func TestAWindowWhoseFileIsNotUTF8StillLoads(t *testing.T) {
	a := newAdapterWorkbench(t)
	id := a.document(t, "notes.md", "# fine")
	if err := os.WriteFile(filepath.Join(a.opts.SessionRoot, "notes.md"), []byte("# bad \xff"), 0o644); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the tab to read the file again", func() bool {
		doc, err := a.kernel.Windows.Content(id)
		return err == nil && strings.Contains(doc.Text, "\xff")
	})
	if got := pageOf(t)((&Windows{windows: a.in.windows}).Content(id)); got["text"] != "# bad �" {
		t.Fatalf("the tab loaded %q", got["text"])
	}
}

// Catches a deck path that cannot cross the wire because a Linux filename need
// not be UTF-8, which would answer the deck's own picture with a 404.
func TestADeckPictureWhoseNameIsNotUTF8IsServed(t *testing.T) {
	a := newAdapterWorkbench(t)
	decks := filepath.Join(a.opts.SessionRoot, "thoughts", "decks")
	if err := os.MkdirAll(decks, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(decks, "deck.md"), []byte("---\nmarp: true\n---\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	err := os.WriteFile(filepath.Join(decks, "image-\xff.png"), []byte("\x89PNG picture"), 0o644)
	if errors.Is(err, syscall.EILSEQ) {
		t.Skip("this filesystem only stores UTF-8 names, as APFS does")
	}
	if err != nil {
		t.Fatal(err)
	}
	id := a.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatMarkdown, Deck: true,
		Source: "thoughts/decks/deck.md"})
	doc, err := a.kernel.Windows.Content(id)
	if err != nil || doc.AssetToken == "" {
		t.Fatalf("the deck carries token %q, %v", doc.AssetToken, err)
	}
	decksOpener, _ := coreAssets(func() *inProcess { return a.in })
	response := httptest.NewRecorder()
	deckAsset(decksOpener).ServeHTTP(response, httptest.NewRequest(http.MethodGet, deckAssetPath+doc.AssetToken+"/image-%FF.png", nil))
	if response.Code != http.StatusOK || response.Body.String() != "\x89PNG picture" {
		t.Fatalf("the picture answered %d %q", response.Code, response.Body.String())
	}
}

// Catches an expected refusal reaching the page as Unknown with no reason, so a
// caller cannot tell a pinned tab or a stale index from any other failure.
func TestExpectedSessionSurfaceRefusalsCarryTheirReasonOverTheWire(t *testing.T) {
	a := newAdapterWorkbench(t)
	if err := os.WriteFile(filepath.Join(a.opts.SessionRoot, "sim.mov"), []byte("video"), 0o644); err != nil {
		t.Fatal(err)
	}
	gallery := a.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets,
		Assets: []workbench.AssetRef{{Source: "sim.mov"}}})
	notes := a.document(t, "notes.md", "# plain")
	var overview string
	for _, tab := range a.kernel.Windows.Surfaces(a.slug()).Tabs {
		if tab.Pinned {
			overview = tab.ID
		}
	}
	if overview == "" {
		t.Fatal("the session has no Overview tab")
	}
	ctx := t.Context()
	for _, tc := range []struct {
		name     string
		call     func() error
		sentinel error
		reason   string
	}{
		{"closing the Overview tab", func() error {
			_, err := a.in.windows.Close(ctx, &qroutonv1.WindowServiceCloseRequest{WindowId: overview})
			return err
		}, core.ErrOverviewWindowPinned, "OVERVIEW_WINDOW_PINNED"},
		{"focusing past the gallery's end", func() error {
			_, err := a.in.windows.FocusAsset(ctx, &qroutonv1.WindowServiceFocusAssetRequest{Session: a.slug(), WindowId: gallery, Index: 2})
			return err
		}, core.ErrAssetIndex, "ASSET_INDEX"},
		{"focusing an asset of a plain document", func() error {
			_, err := a.in.windows.FocusAsset(ctx, &qroutonv1.WindowServiceFocusAssetRequest{Session: a.slug(), WindowId: notes, Index: 1})
			return err
		}, core.ErrNotAssetGallery, "NOT_ASSET_GALLERY"},
		{"answering a plain document", func() error {
			_, err := a.in.windows.SaveAnswers(ctx, &qroutonv1.WindowServiceSaveAnswersRequest{WindowId: notes, Text: "answer"})
			return err
		}, core.ErrNotAnswerable, "NOT_ANSWERABLE"},
		{"revealing a path outside the session", func() error {
			_, err := a.in.sessions.RevealPath(ctx, &qroutonv1.SessionServiceRevealPathRequest{Slug: a.slug(), Path: "/"})
			return err
		}, core.ErrPathOutsideSession, "PATH_OUTSIDE_SESSION"},
		{"loading a bug report of no session", func() error {
			_, err := a.in.bugReports.Load(ctx, &qroutonv1.BugReportServiceLoadRequest{Slug: "nosuchsession", RequestId: "r"})
			return err
		}, core.ErrNoSession, "NO_SESSION"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			err := tc.call()
			var reasons []string
			if s, ok := status.FromError(err); ok {
				for _, detail := range s.Details() {
					if info, ok := detail.(*errdetails.ErrorInfo); ok {
						reasons = append(reasons, info.GetReason())
					}
				}
			}
			if !slices.Contains(reasons, tc.reason) || !errors.Is(api.FromStatus(err), tc.sentinel) {
				t.Fatalf("%v arrived with reasons %v, want %s", err, reasons, tc.reason)
			}
		})
	}
}

func (a *adapterWorkbench) pageWindows(t *testing.T) *Windows {
	t.Helper()
	waitFor(t, "the page's session", func() bool { return *a.in.chrome.target() == a.slug() })
	return &Windows{windows: a.in.windows, terminals: a.in.terminals, chrome: a.in.chrome}
}

type delayedWindows struct {
	qroutonv1.WindowServiceClient
	before func()
}

func (d delayedWindows) OpenShell(ctx context.Context, req *qroutonv1.WindowServiceOpenShellRequest, opts ...grpc.CallOption) (*qroutonv1.WindowServiceOpenShellResponse, error) {
	d.before()
	return d.WindowServiceClient.OpenShell(ctx, req, opts...)
}

func (d delayedWindows) OpenDocument(ctx context.Context, req *qroutonv1.WindowServiceOpenDocumentRequest, opts ...grpc.CallOption) (*qroutonv1.WindowServiceOpenDocumentResponse, error) {
	d.before()
	return d.WindowServiceClient.OpenDocument(ctx, req, opts...)
}

func TestWindowClicksKeepTheirSessionThroughDispatch(t *testing.T) {
	for _, unload := range []bool{false, true} {
		for _, shell := range []bool{false, true} {
			t.Run(fmt.Sprintf("unload=%t/shell=%t", unload, shell), func(t *testing.T) {
				a := newAdapterWorkbench(t)
				a.boot.shell = func(string) []string { return []string{"/bin/sh", "-c", `pwd > "$1"`, "sh", a.marker} }
				const name = "thoughts/notes.md"
				doc := a.document(t, name, "# notes")
				page := a.pageWindows(t)
				other := sessionDir(t, a.opts.Root, "squid")
				page.windows = delayedWindows{a.in.windows, func() {
					if err := a.kernel.OpenSession(other, false); err != nil {
						t.Fatal(err)
					}
					if unload {
						if err := a.kernel.Sessions.Unload(a.slug()); err != nil {
							t.Fatal(err)
						}
					}
					waitFor(t, "the new session", func() bool { return *a.in.chrome.target() == "squid" })
				}}
				var id string
				var err error
				if shell {
					id, err = page.OpenShell()
				} else {
					id, err = page.OpenDocument(name)
				}
				if unload {
					if !errors.Is(err, core.ErrNotFound) || id != "" {
						t.Fatalf("unloaded target opened %q, %v", id, err)
					}
					return
				}
				if err != nil || !slices.Contains(a.tabs(a.slug()), id) {
					t.Fatalf("opened %q, %v in tabs %v", id, err, a.tabs(a.slug()))
				}
				if shell {
					if err := page.Start(id, 80, 24); err != nil {
						t.Fatal(err)
					}
					a.marked(t, a.opts.SessionRoot)
				} else if id != doc {
					t.Fatalf("selected %q, want %q", id, doc)
				}
			})
		}
	}
}

func TestWindowTargetsDistinguishAbsentFromEmpty(t *testing.T) {
	a := newAdapterWorkbench(t)
	a.boot.shell = func(string) []string { return []string{"/bin/cat"} }
	const name = "notes.md"
	doc := a.document(t, name, "one\ntwo")
	ctx := t.Context()
	w := a.in.windows
	if _, err := w.OpenShell(ctx, &qroutonv1.WindowServiceOpenShellRequest{}); err != nil {
		t.Fatal(err)
	}
	if _, err := w.OpenShell(ctx, &qroutonv1.WindowServiceOpenShellRequest{Session: new(string)}); status.Code(err) != codes.NotFound {
		t.Fatalf("empty session opened shell: %v", err)
	}
	if _, err := w.OpenDocument(ctx, &qroutonv1.WindowServiceOpenDocumentRequest{Session: new(string), Name: name}); status.Code(err) != codes.NotFound {
		t.Fatalf("empty session opened document: %v", err)
	}
	slug, line := a.slug(), int32(2)
	req := &qroutonv1.WindowServiceOpenDocumentRequest{Name: name, Session: &slug, Line: &line}
	if _, err := w.OpenDocument(ctx, req); err != nil {
		t.Fatal(err)
	}
	if got, err := w.OpenDocument(ctx, &qroutonv1.WindowServiceOpenDocumentRequest{Name: name}); err != nil || got.GetWindowId() != doc {
		t.Fatalf("legacy open = %v, %v", got, err)
	}
	if got, err := w.Content(ctx, &qroutonv1.WindowServiceContentRequest{WindowId: doc}); err != nil || got.GetDocument().GetLine() != line || got.GetDocument().GetFocus() != 1 {
		t.Fatalf("reopened at %v, %v", got, err)
	}
}

// Catches a line below one reaching a pane, or a refusal the caller can only recognise by its text.
func TestDocumentLinesStartAtOne(t *testing.T) {
	a := newAdapterWorkbench(t)
	const name = "notes.md"
	a.document(t, name, "one\ntwo")
	slug := a.slug()
	for _, line := range []int32{0, -1} {
		_, err := a.in.windows.OpenDocument(t.Context(), &qroutonv1.WindowServiceOpenDocumentRequest{Name: name, Session: &slug, Line: &line})
		if !errors.Is(api.FromStatus(err), api.ErrInvalidLine) {
			t.Errorf("OpenDocument at line %d = %v", line, err)
		}
		if _, err := (&Windows{windows: a.in.windows}).OpenDocumentAt(slug, name, int(line)); !errors.Is(err, api.ErrInvalidLine) {
			t.Errorf("OpenDocumentAt line %d = %v", line, err)
		}
	}
}

// Catches a caller that names no session getting NOT_FOUND on the dashboard,
// where it knows only the refusals it had before sessions were named.
func TestAnUntargetedOpenOnTheDashboardKeepsItsRefusal(t *testing.T) {
	a := newAdapterWorkbench(t)
	if err := (&Sessions{sessions: a.in.sessions}).ShowDashboard(); err != nil {
		t.Fatal(err)
	}
	if _, err := a.in.windows.OpenShell(t.Context(), &qroutonv1.WindowServiceOpenShellRequest{}); !errors.Is(api.FromStatus(err), core.ErrNoShellCommand) {
		t.Errorf("OpenShell = %v", err)
	}
	if _, err := a.in.windows.OpenDocument(t.Context(), &qroutonv1.WindowServiceOpenDocumentRequest{Name: "notes.md"}); !errors.Is(api.FromStatus(err), core.ErrNoEditorCommand) {
		t.Errorf("OpenDocument = %v", err)
	}
}

type overtakenChrome struct {
	qroutonv1.ChromeServiceClient
	during func()
}

func (o overtakenChrome) Snapshot(context.Context, *qroutonv1.ChromeServiceSnapshotRequest, ...grpc.CallOption) (*qroutonv1.ChromeServiceSnapshotResponse, error) {
	o.during()
	return &qroutonv1.ChromeServiceSnapshotResponse{Fields: &qroutonv1.ChromeFields{Slug: "older"}}, nil
}

// Catches a snapshot overwriting the session an event named while it was in
// flight, which would send the next click to the session the page left.
func TestASnapshotNeverOverwritesANewerSession(t *testing.T) {
	chrome := &Chrome{}
	newer := "newer"
	chrome.chrome = overtakenChrome{during: func() { chrome.shown.Store(&newer) }}
	if _, err := chrome.Snapshot(); err != nil {
		t.Fatal(err)
	}
	if got := *chrome.target(); got != newer {
		t.Fatalf("the page's session = %q, want %q", got, newer)
	}
	chrome.chrome = overtakenChrome{during: func() {}}
	if _, err := chrome.Snapshot(); err != nil {
		t.Fatal(err)
	}
	if got := *chrome.target(); got != "older" {
		t.Fatalf("an undisturbed snapshot left the page on %q", got)
	}
}

func TestWindowTargetsFollowPageNavigation(t *testing.T) {
	a := newAdapterWorkbench(t)
	page := a.pageWindows(t)
	sessions := &Sessions{sessions: a.in.sessions}
	if err := sessions.Show("missing"); !errors.Is(err, core.ErrNotFound) {
		t.Fatalf("show missing = %v", err)
	}
	if got := a.kernel.Sessions.Current().Slug(); got != a.slug() {
		t.Fatalf("failed show moved the workbench to %q", got)
	}
	if err := sessions.ShowDashboard(); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "dashboard", func() bool { return *page.chrome.target() == "" })
	if err := sessions.Show(a.slug()); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the session again", func() bool { return *page.chrome.target() == a.slug() })
	if err := sessions.Unload(a.slug()); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "dashboard after unload", func() bool { return *page.chrome.target() == "" })
}

func TestViewerWithoutClipboardReadsVersionedAsset(t *testing.T) {
	a := newAdapterWorkbench(t)
	path := filepath.Join(a.opts.SessionRoot, "capture.png")
	if err := os.WriteFile(path, []byte("first"), 0o644); err != nil {
		t.Fatal(err)
	}
	id := a.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets,
		Assets: []workbench.AssetRef{{Source: "capture.png"}}})
	doc, err := a.kernel.Windows.Content(id)
	if err != nil || len(doc.Assets) != 1 {
		t.Fatalf("gallery = %+v, %v", doc.Assets, err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	hello, err := qroutonv1.NewWorkbenchServiceClient(a.in.Conn).Hello(ctx, &qroutonv1.HelloRequest{Protocol: api.ProtocolVersion})
	if err != nil {
		t.Fatal(err)
	}
	conn := api.Identified(a.in.Conn, hello.GetClientId())
	stream, err := qroutonv1.NewEventServiceClient(conn).Subscribe(ctx, &qroutonv1.SubscribeRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if header, err := stream.Header(); err != nil || len(header.Get(api.SeqHeader)) != 1 {
		t.Fatalf("subscribe = %v, %v", header, err)
	}
	_, err = qroutonv1.NewSessionServiceClient(conn).CopyAsset(ctx, &qroutonv1.SessionServiceCopyAssetRequest{Slug: a.slug(), Path: path})
	if !errors.Is(api.FromStatus(err), core.ErrUnavailable) {
		t.Fatalf("copy without clipboard = %v", err)
	}
	token := strings.Split(strings.TrimPrefix(doc.Assets[0].URL, galleryAssetPath), "/")[0]
	ref := &qroutonv1.AssetRef{Token: token, Asset: &qroutonv1.AssetRef_GalleryIndex{GalleryIndex: 1}}
	assets := qroutonv1.NewAssetServiceClient(conn)
	stat, err := assets.Stat(ctx, &qroutonv1.AssetServiceStatRequest{Asset: ref})
	if err != nil {
		t.Fatal(err)
	}
	req := &qroutonv1.AssetServiceReadRequest{Asset: ref, Version: stat.GetVersion(), Length: int32(stat.GetSize())}
	if read, err := assets.Read(ctx, req); err != nil || string(read.GetData()) != "first" {
		t.Fatalf("read = %q, %v", read.GetData(), err)
	}
	if err := os.WriteFile(path, []byte("second"), 0o644); err != nil {
		t.Fatal(err)
	}
	if _, err := assets.Read(ctx, req); !errors.Is(api.FromStatus(err), api.ErrAssetChanged) {
		t.Fatalf("read after replacement = %v", err)
	}
}

// Catches a tab click that stops the agent ever choosing another tab in that
// session, or a user's click losing to an older choice.
func TestTheAgentAndTheUserEachMoveTheTabStripInTurn(t *testing.T) {
	a := newAdapterWorkbench(t)
	page := a.pageWindows(t)
	first, second := a.document(t, "one.md", "one"), a.document(t, "two.md", "two")
	received := func(want string) {
		t.Helper()
		waitFor(t, "the page to receive "+want+" selected", func() bool {
			var strip struct{ Selected string }
			_ = json.Unmarshal(emitted(t, a.r, windowsEvent), &strip)
			return strip.Selected == want
		})
	}
	click := func(id string) {
		t.Helper()
		if err := page.Select(a.slug(), id); err != nil {
			t.Fatal(err)
		}
		received(id)
	}
	click(first)
	chosen := a.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Label: "three", Content: "three", Select: true})
	received(chosen)
	click(second)
	if err := a.host.Close(t.Context(), chosen); err != nil {
		t.Fatal(err)
	}
	passMount(t, a)
	received(second)
}

// Catches a click on one window's thumbnail moving the tab another window shows.
func TestAThumbnailClickSelectsOnlyInItsOwnWindow(t *testing.T) {
	a := newAdapterWorkbench(t)
	if err := os.WriteFile(filepath.Join(a.opts.SessionRoot, "shot.png"), []byte("image"), 0o644); err != nil {
		t.Fatal(err)
	}
	gallery := a.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets,
		Assets: []workbench.AssetRef{{Source: "shot.png"}}})
	page := a.pageWindows(t)
	shared := a.kernel.Windows.Surfaces(a.slug()).Selected
	if _, err := page.FocusAsset(a.slug(), gallery, 1); err != nil {
		t.Fatal(err)
	}
	tabs, err := a.in.windows.Surfaces(t.Context(), &qroutonv1.WindowServiceSurfacesRequest{Session: a.slug()})
	if err != nil || tabs.GetSurfaces().GetSelected() != gallery {
		t.Fatalf("the clicked gallery is not selected: %v, %v", tabs, err)
	}
	if got := a.kernel.Windows.Surfaces(a.slug()).Selected; got != shared || got == gallery {
		t.Fatalf("the click moved the shared selection to %q", got)
	}
}
