package desktop

import (
	"context"
	"embed"
	"fmt"
	"io"
	"io/fs"
	"net/http"
	"path"
	"reflect"
	"strconv"
	"strings"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/theme"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/protobuf/types/known/timestamppb"
)

// The tree is generated; `make front` produces it.
//
//go:embed all:assets
var assetFS embed.FS

// Lifecycle services are guarded because missing bindings can strand the user
// outside a session or leave a backend-owned draft open.
var frontendServices = []any{Term{}, Sessions{}, Windows{}, FirstRun{}, Placement{}, Assembly{}, Chrome{}, BugReports{}, Ollama{}}

func validateFrontend(assets fs.FS) error {
	bundle, err := bundleText(assets)
	if err != nil {
		return err
	}
	for _, service := range frontendServices {
		typ := reflect.TypeOf(service)
		methods := reflect.PointerTo(typ)
		for i := 0; i < methods.NumMethod(); i++ {
			binding := bindingName(typ, methods.Method(i).Name)
			if !strings.Contains(bundle, binding) {
				return fmt.Errorf(staleFrontendBindingFormat, ErrStaleFrontend, binding)
			}
		}
	}
	return nil
}

// bundleText concatenates every file in the asset tree.
func bundleText(assets fs.FS) (string, error) {
	var bundle strings.Builder
	err := fs.WalkDir(assets, ".", func(path string, entry fs.DirEntry, err error) error {
		if err != nil || entry.IsDir() {
			return err
		}
		body, err := fs.ReadFile(assets, path)
		if err != nil {
			return err
		}
		bundle.Write(body)
		return nil
	})
	return bundle.String(), err
}

// bindingName is the fully qualified name Wails binds a service method under.
func bindingName(typ reflect.Type, method string) string {
	return typ.PkgPath() + "." + typ.Name() + "." + method
}

// asset is a file a deck or gallery shows: its bytes, when it last changed, and
// for a gallery its media type.
type asset struct {
	content  io.ReadSeeker
	modified time.Time
	media    string
}

// deckOpener opens a file beside the deck a token names; galleryOpener opens
// one asset of the gallery a token names. Both refuse anything outside the
// window's session.
type deckOpener func(ctx context.Context, token, rel string) (asset, error)
type galleryOpener func(ctx context.Context, token string, index int) (asset, error)

func assetHandler(assets fs.FS, uiScale func() int, decks deckOpener, galleryOpeners ...galleryOpener) http.Handler {
	mux := http.NewServeMux()
	mux.Handle(rootPath, http.FileServerFS(assets))
	mux.HandleFunc(theme.Path, func(w http.ResponseWriter, _ *http.Request) {
		w.Header().Set(contentTypeHeader, theme.MediaType)
		_, _ = io.WriteString(w, theme.CSS())
	})
	mux.HandleFunc(uiScalePath, func(w http.ResponseWriter, _ *http.Request) {
		percent := config.UIScaleDefault
		if uiScale != nil {
			percent = uiScale()
		}
		w.Header().Set(contentTypeHeader, theme.MediaType)
		w.Header().Set(cacheControlHeader, cacheControlNoStore)
		_, _ = fmt.Fprintf(w, uiScaleCSSFormat, strconv.FormatFloat(float64(percent)/100, 'f', -1, 64))
	})
	mux.HandleFunc(deckAssetPath, deckAsset(decks))
	var open galleryOpener
	if len(galleryOpeners) > 0 {
		open = galleryOpeners[0]
	}
	gallery := galleryAsset(open)
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if strings.HasPrefix(r.URL.Path, galleryAssetPath) {
			gallery(w, r)
			return
		}
		mux.ServeHTTP(w, r)
	})
}

func galleryAsset(open galleryOpener) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		token, rawIndex, split := strings.Cut(strings.TrimPrefix(r.URL.Path, galleryAssetPath), "/")
		index, err := strconv.Atoi(rawIndex)
		if !split || token == "" || index < 1 || err != nil || open == nil || strconv.Itoa(index) != rawIndex || r.URL.RawPath != "" {
			http.NotFound(w, r)
			return
		}
		opened, err := open(r.Context(), token, index)
		if err != nil {
			http.NotFound(w, r)
			return
		}
		serveMedia(w, r, opened, opened.media, map[string]string{cacheControlHeader: cacheControlNoStore, contentTypeOptionsHeader: contentTypeNoSniff})
	}
}

// deckAsset serves a deck's own pictures and video, and only those: the media
// type comes from the extension table rather than from the file, so a path that
// resolves inside the session but is not media is a 404 rather than a read.
func deckAsset(open deckOpener) http.HandlerFunc {
	return func(w http.ResponseWriter, r *http.Request) {
		token, rel, split := strings.Cut(strings.TrimPrefix(r.URL.Path, deckAssetPath), "/")
		var media string
		known := false
		if m, ok := workbench.AssetMedia(rel); ok {
			media, known = m.Type, true
		} else if extra, ok := deckExtraMediaTypes[strings.ToLower(path.Ext(rel))]; ok {
			media, known = extra, true
		}
		if !split || rel == "" || !known || open == nil {
			http.NotFound(w, r)
			return
		}
		opened, err := open(r.Context(), token, rel)
		if err != nil {
			http.NotFound(w, r)
			return
		}
		serveMedia(w, r, opened, media, nil)
	}
}

func serveMedia(w http.ResponseWriter, r *http.Request, opened asset, media string, headers map[string]string) {
	w.Header().Set(contentTypeHeader, media)
	for name, value := range headers {
		w.Header().Set(name, value)
	}
	http.ServeContent(w, r, "", opened.modified, opened.content)
}

// coreAssets open what the core serves through the AssetService of served,
// and find nothing before it answers.
func coreAssets(served func() *inProcess) (deckOpener, galleryOpener) {
	decks := func(ctx context.Context, token, rel string) (asset, error) {
		if in := served(); in != nil {
			return coreAsset(ctx, in.assets, deckRef(token, rel))
		}
		return asset{}, core.ErrNoSuchAsset
	}
	galleries := func(ctx context.Context, token string, index int) (asset, error) {
		if in := served(); in != nil {
			return coreAsset(ctx, in.assets, galleryRef(token, index))
		}
		return asset{}, core.ErrNoSuchAsset
	}
	return decks, galleries
}

// coreAsset is an asset the core serves through AssetService.
func coreAsset(ctx context.Context, assets qroutonv1.AssetServiceClient, ref *qroutonv1.AssetRef) (asset, error) {
	resp, err := assets.Stat(ctx, &qroutonv1.AssetServiceStatRequest{Asset: ref})
	if err != nil {
		return asset{}, api.FromStatus(err)
	}
	reader := &assetReader{ctx: ctx, assets: assets, ref: ref, size: resp.GetSize(), modified: resp.GetModified()}
	return asset{content: reader, modified: resp.GetModified().AsTime(), media: resp.GetMediaType()}, nil
}

func deckRef(token, rel string) *qroutonv1.AssetRef {
	return &qroutonv1.AssetRef{Token: token, Asset: &qroutonv1.AssetRef_DeckPath{DeckPath: rel}}
}

func galleryRef(token string, index int) *qroutonv1.AssetRef {
	return &qroutonv1.AssetRef{Token: token, Asset: &qroutonv1.AssetRef_GalleryIndex{GalleryIndex: int32(index)}}
}

// assetReader reads an asset a chunk at a time, so a video seeks without the
// whole file crossing the wire.
type assetReader struct {
	ctx      context.Context
	assets   qroutonv1.AssetServiceClient
	ref      *qroutonv1.AssetRef
	size     int64
	modified *timestamppb.Timestamp
	at       int64
	chunk    []byte
	from     int64
}

func (a *assetReader) Read(p []byte) (int, error) {
	if a.at >= a.size {
		return 0, io.EOF
	}
	if a.at < a.from || a.at >= a.from+int64(len(a.chunk)) {
		resp, err := a.assets.Read(a.ctx, &qroutonv1.AssetServiceReadRequest{Asset: a.ref, Offset: a.at, Length: api.AssetChunk,
			Size: a.size, Modified: a.modified})
		if err != nil {
			return 0, api.FromStatus(err)
		}
		if len(resp.GetData()) == 0 {
			return 0, io.ErrUnexpectedEOF
		}
		a.chunk, a.from = resp.GetData(), a.at
	}
	n := copy(p[:min(int64(len(p)), a.size-a.at)], a.chunk[a.at-a.from:])
	a.at += int64(n)
	return n, nil
}

func (a *assetReader) Seek(offset int64, whence int) (int64, error) {
	switch whence {
	case io.SeekStart:
	case io.SeekCurrent:
		offset += a.at
	case io.SeekEnd:
		offset += a.size
	default:
		return 0, ErrAssetSeek
	}
	if offset < 0 {
		return 0, ErrAssetSeek
	}
	a.at = offset
	return offset, nil
}
