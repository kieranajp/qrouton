package core

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"reflect"
	"strconv"
	"strings"
	"sync"
	"testing"

	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
)

func TestAssetGalleryRegistryContentReadAndAssetRoute(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	root := w.shown().Root()
	for _, name := range []string{"first.PNG", "second.webp"} {
		if err := os.WriteFile(filepath.Join(root, name), []byte("asset "+name), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets,
		Assets: []workbench.AssetRef{{Source: "first.PNG"}, {Source: "second.webp"}, {Source: "first.PNG"}}})
	if err != nil {
		t.Fatal(err)
	}
	page, err := w.Content(id)
	if err != nil || page.CurrentIndex != 1 || page.Revision != 1 || len(page.Assets) != 3 || page.Assets[0].URL == page.Assets[2].URL {
		t.Fatalf("content = %+v, %v", page, err)
	}
	text, err := w.readWindow(id, false)
	if err != nil || text.Terminal != nil || text.Text != "1. first.PNG\n2. second.webp\n3. first.PNG\nCurrent asset: 1 of 3" {
		t.Fatalf("read = %q, %v", text.Text, err)
	}
	if body, media, ok := readGallery(w, page.Assets[1].URL); !ok || media != "image/webp" || body != "asset second.webp" {
		t.Fatalf("asset = %q %q %v", body, media, ok)
	}
	for _, path := range []string{"/gallery/bad/1", strings.TrimSuffix(page.Assets[0].URL, "1") + "0", page.Assets[0].URL + "/extra"} {
		if _, _, ok := readGallery(w, path); ok {
			t.Errorf("%s answered", path)
		}
	}
}

func TestAssetGalleryPayloadCarriesEachEntrysKind(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	root := w.shown().Root()
	names := []string{"a.png", "b.mp4", "c.mov", "d.m4v", "a.png"}
	refs := make([]workbench.AssetRef, len(names))
	for i, name := range names {
		if err := os.WriteFile(filepath.Join(root, name), []byte("asset"), 0o644); err != nil {
			t.Fatal(err)
		}
		refs[i] = workbench.AssetRef{Source: name}
	}
	id, err := w.openWindow(w.shown(), workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets, Assets: refs})
	if err != nil {
		t.Fatal(err)
	}
	page, err := w.Content(id)
	if err != nil || len(page.Assets) != len(names) {
		t.Fatalf("content = %+v, %v", page, err)
	}
	for i, want := range []string{"image", "video", "video", "video", "image"} {
		if page.Assets[i].Kind != want || page.Assets[i].Source != names[i] {
			t.Errorf("asset %d = %+v, want kind %s", i, page.Assets[i], want)
		}
	}
}

func TestAssetGalleryDesktopAdmissionRejectsMalformedOptions(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	root := w.shown().Root()
	if err := os.WriteFile(filepath.Join(root, "ok.png"), []byte("asset"), 0o644); err != nil {
		t.Fatal(err)
	}
	cases := []workbench.WindowOptions{
		{Kind: workbench.KindDocument, Format: workbench.FormatAssets},
		{Kind: workbench.KindTerminal, Format: workbench.FormatAssets, Assets: []workbench.AssetRef{{Source: "ok.png"}}, Command: []string{"true"}},
		{Kind: workbench.KindDocument, Format: workbench.FormatAssets, Source: "ok.png", Assets: []workbench.AssetRef{{Source: "ok.png"}}},
		{Kind: workbench.KindDocument, Format: workbench.FormatAssets, Deck: true, Assets: []workbench.AssetRef{{Source: "ok.png"}}},
		{Kind: workbench.KindDocument, Format: workbench.FormatMarkdown, Assets: []workbench.AssetRef{{Source: "ok.png"}}},
		{Kind: workbench.KindDocument, Format: workbench.FormatAssets, Assets: []workbench.AssetRef{{Source: "missing.png"}}},
	}
	for i, opts := range cases {
		if _, err := w.openWindow(w.shown(), opts); err == nil {
			t.Errorf("case %d accepted", i)
		}
	}
	if len(w.list()) != 0 {
		t.Fatalf("invalid opens registered %v", w.list())
	}
}

func openTestGallery(t *testing.T, w *Windows, owner *SessionState) string {
	t.Helper()
	if err := os.WriteFile(filepath.Join(owner.Root(), "asset.png"), []byte("asset"), 0o644); err != nil {
		t.Fatal(err)
	}
	id, err := w.openWindow(owner, workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets, Assets: []workbench.AssetRef{{Source: "asset.png"}, {Source: "asset.png"}, {Source: "asset.png"}}})
	if err != nil {
		t.Fatal(err)
	}
	return id
}

func TestAssetFocusCommitsOwnerKindBoundsAndRevisionTogether(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	other := w.sessions.add(t.TempDir(), nil, nil)
	id := openTestGallery(t, w, owner)
	elsewhere := openTestGallery(t, w, other)
	plain, err := w.openWindow(owner, workbench.WindowOptions{Kind: workbench.KindDocument, Select: true})
	if err != nil {
		t.Fatal(err)
	}
	before, _ := w.Content(id)
	for _, request := range []struct {
		slug, id string
		index    int
	}{
		{owner.Slug(), id, 0}, {owner.Slug(), id, -1}, {owner.Slug(), id, 4},
		{owner.Slug(), plain, 1}, {owner.Slug(), "missing", 1}, {other.Slug(), id, 1}, {owner.Slug(), elsewhere, 1},
	} {
		if _, err := w.FocusAsset(request.slug, request.id, request.index); err == nil {
			t.Fatalf("accepted %+v", request)
		}
		after, _ := w.Content(id)
		if !reflect.DeepEqual(before, after) || w.Surfaces(owner.Slug()).Selected != plain {
			t.Fatal("failed focus changed gallery or tab selection")
		}
	}
	for n, index := range []int{3, 3, 1} {
		selected, err := w.FocusAsset(owner.Slug(), id, index)
		if err != nil || selected.CurrentIndex != index || selected.Revision != uint64(n+2) {
			t.Fatalf("selection = %+v, %v", selected, err)
		}
		after, _ := w.Content(id)
		if !reflect.DeepEqual(after.Assets, before.Assets) || w.Surfaces(owner.Slug()).Selected != id {
			t.Fatal("focus changed identity/order/token or missed tab")
		}
	}
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	server, err := serveControl(socket, w, other, controlHooks{})
	if err != nil {
		t.Fatal(err)
	}
	defer server.Close()
	host := (workbench.Handle{Socket: socket, SessionRoot: owner.Root()}).WindowHost()
	if _, err := host.FocusAsset(context.Background(), id, 2); err == nil {
		t.Fatal("socket borrowed the supplied root's ownership")
	}
	current, _ := w.Content(id)
	if current.Revision != 4 || current.CurrentIndex != 1 {
		t.Fatal("cross-session request mutated gallery")
	}
}

func TestConcurrentAssetFocusFollowsDesktopCommitOrder(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	id := openTestGallery(t, w, owner)
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	server, err := serveControl(socket, w, owner, controlHooks{})
	if err != nil {
		t.Fatal(err)
	}
	defer server.Close()
	host := (workbench.Handle{Socket: socket, SessionRoot: owner.Root()}).WindowHost()
	results := make(chan workbench.AssetSelection, 30)
	failures := make(chan error, 30)
	var group sync.WaitGroup
	for i := 0; i < 30; i++ {
		group.Go(func() {
			var result workbench.AssetSelection
			var err error
			if i%2 == 0 {
				result, err = w.FocusAsset(owner.Slug(), id, i%3+1)
			} else {
				result, err = host.FocusAsset(context.Background(), id, i%3+1)
			}
			if err != nil {
				failures <- err
				return
			}
			results <- result
		})
	}
	group.Wait()
	close(results)
	close(failures)
	for err := range failures {
		t.Error(err)
	}
	revisions := map[uint64]bool{}
	var latest workbench.AssetSelection
	for result := range results {
		if revisions[result.Revision] {
			t.Fatal("duplicate commit revision")
		}
		revisions[result.Revision] = true
		if result.Revision > latest.Revision {
			latest = result
		}
	}
	doc, _ := w.Content(id)
	if len(revisions) != 30 || doc.Revision != 31 || doc.CurrentIndex != latest.CurrentIndex {
		t.Fatal(fmt.Sprintf("final state %+v disagrees with commits %+v", doc, latest))
	}
}

func TestAssetTokensOnlyReachLiveAdmittedEntries(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	other := w.sessions.add(t.TempDir(), nil, nil)
	first := openTestGallery(t, w, owner)
	second := openTestGallery(t, w, other)
	deck, err := w.openWindow(owner, workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatMarkdown, Deck: true, Source: "deck.md"})
	if err != nil {
		t.Fatal(err)
	}
	deckWindow, _ := w.window(deck)
	page, _ := w.Content(first)
	otherPage, _ := w.Content(second)
	status := func(url string) int {
		if _, _, ok := readGallery(w, url); ok {
			return http.StatusOK
		}
		return http.StatusNotFound
	}
	prefix := strings.TrimSuffix(page.Assets[0].URL, "1")
	for _, url := range []string{prefix + "4", prefix + "-1", prefix + "+1", prefix + "01", prefix + "1/neighbor.png", prefix + "../1", prefix + "%2e%2e/1", prefix + "1%2f..%2f2", prefix + "1.png", "/gallery/" + deckWindow.asset + "/1"} {
		if got := status(url); got != http.StatusNotFound {
			t.Errorf("%s = %d", url, got)
		}
	}
	if err := os.WriteFile(filepath.Join(owner.Root(), "neighbor.png"), []byte("neighbor"), 0o644); err != nil {
		t.Fatal(err)
	}
	if got := status(prefix + "neighbor.png"); got != 404 {
		t.Fatal("unlisted neighbor available")
	}
	if err := w.Close(first); err != nil {
		t.Fatal(err)
	}
	if status(page.Assets[0].URL) != 404 || status(otherPage.Assets[0].URL) != 200 {
		t.Fatal("closing one gallery changed another token")
	}
	if _, err := w.FocusAsset(owner.Slug(), first, 1); err == nil {
		t.Fatal("focused closed gallery")
	}
	w.sessions.boot.teardown = w.stop
	w.sessions.retire(other)
	if status(otherPage.Assets[0].URL) != 404 {
		t.Fatal("retired gallery token is live")
	}
	if _, err := w.focusAsset(other, second, 1, true); err == nil {
		t.Fatal("focused retired gallery")
	}
}

func TestGalleryAssetRevalidatesChangedFilesAndRefreshesUnchangedMetadata(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	root := owner.Root()
	home := t.TempDir()
	if err := os.Symlink(home, filepath.Join(root, "thoughts")); err != nil {
		t.Fatal(err)
	}
	name := filepath.Join(home, "capture.png")
	if err := os.WriteFile(name, []byte("before"), 0o644); err != nil {
		t.Fatal(err)
	}
	options := workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets, Assets: []workbench.AssetRef{{Source: "thoughts/capture.png"}, {Source: "thoughts/capture.png"}}}
	old, err := w.openWindow(owner, options)
	if err != nil {
		t.Fatal(err)
	}
	before, _ := w.Content(old)
	info, err := os.Stat(name)
	if err != nil {
		t.Fatal(err)
	}
	read := func(url string) gallerySource {
		body, _, ok := readGallery(w, url)
		if !ok {
			return gallerySource{Code: http.StatusNotFound}
		}
		return gallerySource{Code: http.StatusOK, Body: body}
	}
	if got := read(before.Assets[0].URL); got.Body != "before" {
		t.Fatal("initial bytes missing")
	}
	if _, err := w.FocusAsset(owner.Slug(), old, 2); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(name, []byte("after!"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(name, info.ModTime(), info.ModTime()); err != nil {
		t.Fatal(err)
	}
	if err := w.Close(old); err != nil {
		t.Fatal(err)
	}
	fresh, err := w.openWindow(owner, options)
	if err != nil {
		t.Fatal(err)
	}
	after, _ := w.Content(fresh)
	if old == fresh || before.Assets[0].URL == after.Assets[0].URL || after.CurrentIndex != 1 || after.Revision != 1 {
		t.Fatal("reopen retained old lifetime")
	}
	response := read(after.Assets[0].URL)
	if response.Code != 200 || response.Body != "after!" {
		t.Fatalf("fresh bytes = %+v", response)
	}
	if read(before.Assets[0].URL).Code != 404 {
		t.Fatal("old URL still available")
	}
	if err := os.Remove(name); err != nil {
		t.Fatal(err)
	}
	if read(after.Assets[0].URL).Code != 404 {
		t.Fatal("deleted file still available")
	}
	if err := os.Mkdir(name, 0o755); err != nil {
		t.Fatal(err)
	}
	if read(after.Assets[0].URL).Code != 404 {
		t.Fatal("directory still available")
	}
	if err := os.Remove(name); err != nil {
		t.Fatal(err)
	}
	external := filepath.Join(t.TempDir(), "outside.png")
	if err := os.WriteFile(external, []byte("outside"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(external, name); err != nil {
		t.Fatal(err)
	}
	if read(after.Assets[0].URL).Code != 404 {
		t.Fatal("external symlink acquired authority")
	}
	w.stopAll()
	if read(after.Assets[0].URL).Code != 404 {
		t.Fatal("shutdown token still available")
	}
}

func TestAcceptedAssetOpenCannotOutliveSessionRetirement(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	openTestGallery(t, w, owner)
	accepted, client := net.Pipe()
	defer client.Close()
	control := &control{windows: w, owner: owner}
	go control.handle(accepted)
	w.sessions.boot.teardown = w.stop
	w.sessions.retire(owner)
	options := workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets, Assets: []workbench.AssetRef{{Source: "asset.png"}}}
	if err := json.NewEncoder(client).Encode(workbench.Request{Op: workbench.OpOpen, Options: &options}); err != nil {
		t.Fatal(err)
	}
	var response workbench.Response
	if err := json.NewDecoder(client).Decode(&response); err != nil {
		t.Fatal(err)
	}
	if response.Error == "" || response.ID != "" || len(w.list()) != 0 {
		t.Fatalf("retired open = %+v, tabs %v", response, w.list())
	}
	other := w.sessions.add(t.TempDir(), nil, nil)
	openTestGallery(t, w, other)
	w.stopAll()
	if _, err := w.openWindow(other, options); err == nil {
		t.Fatal("gallery opened after shutdown")
	}
}

// galleryURL reads a gallery asset's URL back into the token and index
// the core opens it by, refusing anything the core would not have written.
func galleryURL(url string) (string, int, bool) {
	token, raw, ok := strings.Cut(strings.TrimPrefix(url, "/gallery/"), "/")
	index, err := strconv.Atoi(raw)
	if !ok || !strings.HasPrefix(url, "/gallery/") || err != nil || strconv.Itoa(index) != raw || token == "" {
		return "", 0, false
	}
	return token, index, true
}

// readGallery is what one gallery URL answers through the core: the asset's
// bytes and media type, or nothing.
func readGallery(w *Windows, url string) (body, media string, ok bool) {
	token, index, ok := galleryURL(url)
	if !ok {
		return "", "", false
	}
	file, media, err := w.OpenGalleryAsset(token, index)
	if err != nil {
		return "", "", false
	}
	defer file.Close()
	data, err := io.ReadAll(file)
	if err != nil {
		return "", "", false
	}
	return string(data), media, true
}

// gallerySource is one gallery read: 200 with the bytes, or 404.
type gallerySource struct {
	Code int
	Body string
}

func galleryFile(t *testing.T, root, name string) {
	t.Helper()
	path := filepath.Join(root, "thoughts", name)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("asset"), 0o644); err != nil {
		t.Fatal(err)
	}
}

// Catches a second click opening a duplicate tab or showing an old list, and a
// user's click closing or reusing an agent's gallery of the same name.
func TestOpenGalleryKeepsOneCurrentTabForEachFolder(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	galleryFile(t, owner.Root(), "assets/retry/02.png")
	const folder = "thoughts/assets/retry"
	agents, err := w.openWindow(owner, workbench.WindowOptions{
		Kind: workbench.KindDocument, Format: workbench.FormatAssets, Label: "retry",
		Assets: []workbench.AssetRef{{Source: folder + "/02.png"}},
	})
	if err != nil {
		t.Fatal(err)
	}
	open := func(folder string, want ...string) string {
		t.Helper()
		id, err := w.OpenGallery(owner.Slug(), folder)
		if err != nil {
			t.Fatal(err)
		}
		page, err := w.Content(id)
		if err != nil || len(page.Assets) != len(want) {
			t.Fatalf("content = %+v, %v; want %v", page, err, want)
		}
		for i, name := range want {
			if page.Assets[i].Source != name {
				t.Errorf("asset %d = %s, want %s", i+1, page.Assets[i].Source, name)
			}
		}
		if selected := w.Surfaces(owner.Slug()).Selected; selected != id {
			t.Fatalf("selected %q, want %q", selected, id)
		}
		return id
	}
	first := open(folder, folder+"/02.png")
	if err := w.Select(owner.Slug(), agents); err != nil {
		t.Fatal(err)
	}
	if again := open(folder, folder+"/02.png"); again != first || first == agents || len(w.list()) != 2 {
		t.Fatalf("opened %q then %q beside the agent's %q, tabs %v", first, again, agents, w.list())
	}
	galleryFile(t, owner.Root(), "assets/retry/01.png")
	fresh := open(folder, folder+"/01.png", folder+"/02.png")
	if fresh == first || w.exists(first) || !w.exists(agents) || len(w.list()) != 2 {
		t.Fatalf("after a new file, %q replaced %q among %v", fresh, first, w.list())
	}
	galleryFile(t, owner.Root(), "assets/loose.png")
	if loose := open("thoughts/assets", "thoughts/assets/loose.png"); !w.exists(fresh) || loose == fresh {
		t.Fatalf("the loose files opened as %q over %q", loose, fresh)
	}
}

// Catches a click reading a folder that is no gallery.
func TestOpenGalleryRefusesEverythingButAnAssetFolder(t *testing.T) {
	t.Parallel()
	w, _ := testWindows(t)
	owner := w.shown()
	for _, name := range []string{"shared/a.png", "assets/platform/mac/a.png", "assets/scripts/run.sh"} {
		galleryFile(t, owner.Root(), name)
	}
	for _, folder := range []string{
		"thoughts/shared", "thoughts/assets/platform/mac", "thoughts/assets/../shared", "thoughts/assets/..", "thoughts/assets/scripts", "",
	} {
		if id, err := w.OpenGallery(owner.Slug(), folder); !errors.Is(err, status.ErrNoSuchGallery) {
			t.Errorf("%q opened %q, %v", folder, id, err)
		}
	}
	if len(w.list()) != 0 {
		t.Fatalf("refused folders opened %v", w.list())
	}
}

// Catches a folder named like an editor's tab selecting or stopping that editor, or the editor
// taking the gallery's place.
func TestAFolderGalleryAndAnEditorOfTheSameNameStayApart(t *testing.T) {
	t.Parallel()
	for _, editorFirst := range []bool{true, false} {
		w, _ := testWindows(t)
		owner := w.shown()
		const folder = "thoughts/assets/report.txt:12"
		galleryFile(t, owner.Root(), "assets/report.txt:12/01.png")
		w.newDocument = func(_ *SessionState, _ string, line int) (workbench.WindowOptions, error) {
			return workbench.WindowOptions{
				Kind: workbench.KindTerminal, Label: "Editor", Command: []string{"/bin/cat"},
				Source: fmt.Sprintf("thoughts/assets/report.txt:%d", line),
			}, nil
		}
		gallery := func() string {
			t.Helper()
			id, err := w.OpenGallery(owner.Slug(), folder)
			if err != nil {
				t.Fatal(err)
			}
			if page, err := w.Content(id); err != nil || len(page.Assets) == 0 {
				t.Fatalf("the gallery opened %+v, %v", page, err)
			}
			return id
		}
		editor := func() string {
			t.Helper()
			id, err := w.OpenDocumentAt(owner.Slug(), "thoughts/assets/report.txt", 12)
			if err != nil {
				t.Fatal(err)
			}
			if err := w.Write(id, []byte("unsaved")); err != nil {
				t.Fatalf("the editor is not running: %v", err)
			}
			return id
		}
		var shown, edited string
		if editorFirst {
			edited, shown = editor(), gallery()
		} else {
			shown, edited = gallery(), editor()
		}
		if again := gallery(); again != shown || editor() != edited {
			t.Fatalf("editor first %v: the gallery went from %q to %q", editorFirst, shown, again)
		}
		galleryFile(t, owner.Root(), "assets/report.txt:12/02.png")
		fresh := gallery()
		if fresh == shown || w.exists(shown) || editor() != edited || len(w.list()) != 2 {
			t.Fatalf("editor first %v: %q replaced %q among %v", editorFirst, fresh, shown, w.list())
		}
		agents, err := w.openAgentWindow(owner, workbench.WindowOptions{
			Kind: workbench.KindTerminal, Label: "Editor", Source: folder, Command: []string{"/bin/cat"},
		})
		if err != nil || agents == fresh || !w.exists(fresh) {
			t.Fatalf("editor first %v: the agent's %q closed the gallery %q, %v", editorFirst, agents, fresh, err)
		}
	}
}
