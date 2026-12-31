package api

import (
	"bytes"
	"errors"
	"os"
	"path"
	"path/filepath"
	"syscall"
	"testing"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc/codes"
)

// longVideo spans one full read and part of a second.
func longVideo() []byte {
	video := make([]byte, AssetChunk+AssetChunk/2)
	for i := range video {
		video[i] = byte(i * 7 >> 3)
	}
	return video
}

// openedVideo is a gallery's only asset, as a window that has just measured it holds it.
type openedVideo struct {
	assets qroutonv1.AssetServiceClient
	ref    *qroutonv1.AssetRef
	stat   *qroutonv1.AssetServiceStatResponse
	path   string
}

func openVideo(t *testing.T, content []byte) openedVideo {
	t.Helper()
	b := serveBench(t, nil)
	v := openedVideo{path: b.write(t, "sim.mov", string(content))}
	conn := hello(t, b.p)
	v.assets = qroutonv1.NewAssetServiceClient(conn)
	resp, err := qroutonv1.NewWindowServiceClient(conn).Content(t.Context(), &qroutonv1.WindowServiceContentRequest{WindowId: b.gallery(t, "sim.mov")})
	if err != nil || len(resp.GetDocument().GetAssets()) != 1 {
		t.Fatalf("the gallery holds %v, %v", resp.GetDocument().GetAssets(), err)
	}
	token := path.Base(path.Dir(resp.GetDocument().GetAssets()[0].GetUrl()))
	v.ref = &qroutonv1.AssetRef{Token: token, Asset: &qroutonv1.AssetRef_GalleryIndex{GalleryIndex: 1}}
	if v.stat, err = v.assets.Stat(t.Context(), &qroutonv1.AssetServiceStatRequest{Asset: v.ref}); err != nil {
		t.Fatal(err)
	}
	return v
}

func (v openedVideo) read(t *testing.T, offset int64, length int32) ([]byte, error) {
	t.Helper()
	resp, err := v.assets.Read(t.Context(), &qroutonv1.AssetServiceReadRequest{Asset: v.ref, Version: v.stat.GetVersion(), Offset: offset, Length: length})
	return resp.GetData(), err
}

// Catches a gallery read that loses or repeats bytes where one answer ends and
// the next begins, or answers more than a message can carry.
func TestAReadCrossesTheChunkLimitWithoutLosingItsPlace(t *testing.T) {
	video := longVideo()
	v := openVideo(t, video)
	if v.stat.GetSize() != int64(len(video)) || v.stat.GetMediaType() != "video/quicktime" {
		t.Fatalf("stat = %v", v.stat)
	}
	const from = 100
	first, err := v.read(t, from, 2*AssetChunk)
	if err != nil || !bytes.Equal(first, video[from:from+AssetChunk]) {
		t.Fatalf("the first read answered %d bytes, %v, want the %d from %d", len(first), err, AssetChunk, from)
	}
	next := int64(from + len(first))
	rest, err := v.read(t, next, 2*AssetChunk)
	if err != nil || !bytes.Equal(rest, video[next:]) {
		t.Fatalf("the second read answered %d bytes, %v, want the last %d", len(rest), err, len(video)-int(next))
	}
	if end, err := v.read(t, int64(len(video)), AssetChunk); err != nil || len(end) != 0 {
		t.Fatalf("a read from the end = %d bytes, %v", len(end), err)
	}
	unknown := &qroutonv1.AssetRef{Token: "notatoken", Asset: v.ref.GetAsset()}
	_, err = v.assets.Stat(t.Context(), &qroutonv1.AssetServiceStatRequest{Asset: unknown})
	refusedWith(t, err, codes.NotFound, "NOT_FOUND", core.ErrNotFound)
}

// Catches a read that joins two files when the one it serves is replaced part
// way, including by a twin that size and modification time cannot tell apart.
func TestAFileReplacedMidReadEndsTheRead(t *testing.T) {
	for _, tc := range []struct {
		name          string
		extra         int
		twin, inPlace bool
	}{
		{"by a longer file", 1, false, false},
		{"by a file of the same size and time", 0, true, false},
		{"by writing over it", 1, false, true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			video := longVideo()
			v := openVideo(t, video)
			if first, err := v.read(t, 0, AssetChunk); err != nil || len(first) != AssetChunk {
				t.Fatalf("the read before the swap = %d bytes, %v", len(first), err)
			}
			before, err := os.Stat(v.path)
			if err != nil {
				t.Fatal(err)
			}
			replacement := v.path
			if !tc.inPlace {
				replacement += ".new"
			}
			if err := os.WriteFile(replacement, bytes.Repeat([]byte("x"), len(video)+tc.extra), 0o644); err != nil {
				t.Fatal(err)
			}
			if tc.twin {
				if err := os.Chtimes(replacement, before.ModTime(), before.ModTime()); err != nil {
					t.Fatal(err)
				}
			}
			if !tc.inPlace {
				if err := os.Rename(replacement, v.path); err != nil {
					t.Fatal(err)
				}
			}
			after, err := os.Stat(v.path)
			if err != nil || tc.twin && (after.Size() != before.Size() || !after.ModTime().Equal(before.ModTime())) {
				t.Fatalf("the twin is distinguishable: %v, %v", after, err)
			}
			_, err = v.read(t, AssetChunk, AssetChunk)
			refusedWith(t, err, codes.Aborted, "ASSET_CHANGED", ErrAssetChanged)
		})
	}
}

// Catches a deck path that cannot cross the wire because a Linux filename need
// not be UTF-8, which would lose the deck's own picture.
func TestADeckPictureWhoseNameIsNotUTF8IsServed(t *testing.T) {
	const picture = "\x89PNG picture"
	b := serveBench(t, nil)
	const deck = "thoughts/decks/deck.md"
	content := "---\nmarp: true\n---\n"
	decks := filepath.Dir(b.write(t, deck, content))
	err := os.WriteFile(filepath.Join(decks, "image-\xff.png"), []byte(picture), 0o644)
	if errors.Is(err, syscall.EILSEQ) {
		t.Skip("this filesystem only stores UTF-8 names, as APFS does")
	}
	if err != nil {
		t.Fatal(err)
	}
	id := b.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatMarkdown, Deck: true, Source: deck, Content: content})
	conn := hello(t, b.p)
	resp, err := qroutonv1.NewWindowServiceClient(conn).Content(t.Context(), &qroutonv1.WindowServiceContentRequest{WindowId: id})
	if err != nil || resp.GetDocument().GetAssetToken() == "" {
		t.Fatalf("the deck carries token %q, %v", resp.GetDocument().GetAssetToken(), err)
	}
	assets := qroutonv1.NewAssetServiceClient(conn)
	ref := &qroutonv1.AssetRef{Token: resp.GetDocument().GetAssetToken(), Asset: &qroutonv1.AssetRef_DeckPath{DeckPath: []byte("image-\xff.png")}}
	stat, err := assets.Stat(t.Context(), &qroutonv1.AssetServiceStatRequest{Asset: ref})
	if err != nil {
		t.Fatal(err)
	}
	read, err := assets.Read(t.Context(), &qroutonv1.AssetServiceReadRequest{Asset: ref, Version: stat.GetVersion(), Length: AssetChunk})
	if err != nil || string(read.GetData()) != picture {
		t.Fatalf("the picture read as %q, %v", read.GetData(), err)
	}
}
