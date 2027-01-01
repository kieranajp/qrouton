package api

import (
	"context"

	"google.golang.org/protobuf/proto"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

// A client keeps its place across reconnects. Only live changes can
// discard a choice. A replay may predate the tab it chose.
type viewState struct {
	slug string
	// moved is set while a client with no stream navigates, so the place it
	// asks to resume at is out of date.
	moved    bool
	selected map[string]tabChoice
	aims     map[string]viewAim
}

// tabChoice is a client's own selection, which stands until the workbench
// makes a choice newer than after.
type tabChoice struct {
	id    string
	after uint64
}

func hasTab(tabs *qroutonv1.Surfaces, id string) bool {
	for _, tab := range tabs.GetTabs() {
		if tab.GetId() == id {
			return true
		}
	}
	return false
}

// forgetTabs drops the choice of a closed tab, unless another tab took over its gallery.
func (v *viewState) forgetTabs(previous, tabs *qroutonv1.Surfaces) {
	slug := tabs.GetSession()
	own := v.selected[slug]
	if own.id == "" || hasTab(tabs, own.id) {
		return
	}
	if own.id = successor(previous, tabs, own.id); own.id == "" {
		delete(v.selected, slug)
		return
	}
	v.selected[slug] = own
}

func successor(previous, tabs *qroutonv1.Surfaces, id string) string {
	for _, closed := range previous.GetTabs() {
		if closed.GetId() != id || closed.GetGallery() == "" {
			continue
		}
		for _, tab := range tabs.GetTabs() {
			if tab.GetGallery() == closed.GetGallery() {
				return tab.GetId()
			}
		}
	}
	return ""
}

func (v *viewState) tabs(tabs *qroutonv1.Surfaces, choice uint64) *qroutonv1.Surfaces {
	if v == nil {
		return tabs
	}
	own := v.selected[tabs.GetSession()]
	if own.id == "" || choice > own.after || !hasTab(tabs, own.id) {
		return tabs
	}
	return &qroutonv1.Surfaces{Session: tabs.Session, Tabs: tabs.Tabs, Selected: own.id}
}

func (h *Hub) projectTabs(ctx context.Context, tabs *qroutonv1.Surfaces, choice uint64) *qroutonv1.Surfaces {
	h.mu.Lock()
	defer h.mu.Unlock()
	if known := h.byID[clientID(ctx)]; known != nil && known.view {
		return known.tabs(tabs, choice)
	}
	return tabs
}

type windowService struct {
	qroutonv1.UnimplementedWindowServiceServer
	hub       *Hub
	windows   *core.Windows
	terminals *terminalService
}

func (w *windowService) ListTerminals(_ context.Context, req *qroutonv1.ListTerminalsRequest) (*qroutonv1.ListTerminalsResponse, error) {
	resp := &qroutonv1.ListTerminalsResponse{}
	for _, terminal := range w.windows.Terminals(req.GetSession()) {
		listed := &qroutonv1.SessionTerminal{Lifetime: w.terminals.hub.lifetime(terminal.ID), TerminalId: terminal.ID, Kind: terminalKind(terminal.Kind)}
		if terminal.Size != nil {
			listed.Size = &qroutonv1.TerminalSize{Cols: int32(terminal.Size.Cols), Rows: int32(terminal.Size.Rows)}
		}
		resp.Terminals = append(resp.Terminals, listed)
	}
	return resp, nil
}

func (w *windowService) OpenShell(_ context.Context, req *qroutonv1.WindowServiceOpenShellRequest) (*qroutonv1.WindowServiceOpenShellResponse, error) {
	id, err := w.windows.OpenShell(req.GetSession())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.WindowServiceOpenShellResponse{WindowId: id}, nil
}

func (w *windowService) OpenDocument(ctx context.Context, req *qroutonv1.WindowServiceOpenDocumentRequest) (*qroutonv1.WindowServiceOpenDocumentResponse, error) {
	if req.Line != nil && req.GetLine() < 1 {
		return nil, ErrInvalidLine
	}
	id, err := w.openDocument(ctx, req.GetSession(), req.GetName(), req.GetLine())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.WindowServiceOpenDocumentResponse{WindowId: id}, nil
}

func (w *windowService) openDocument(ctx context.Context, slug, name string, line int32) (string, error) {
	if !w.hub.isView(ctx) {
		return w.windows.OpenDocumentAt(slug, name, int(line))
	}
	return w.windows.OpenDocumentInView(slug, name, int(line), func(id string, doc *core.Document) error {
		if doc != nil {
			return w.hub.showTab(ctx, slug, id, line, document(*doc))
		}
		return w.hub.selectTab(ctx, slug, id)
	})
}

func (w *windowService) OpenGallery(ctx context.Context, req *qroutonv1.WindowServiceOpenGalleryRequest) (*qroutonv1.WindowServiceOpenGalleryResponse, error) {
	slug := req.GetSession()
	var id string
	var err error
	if w.hub.isView(ctx) {
		id, err = w.windows.OpenGalleryInView(slug, req.GetFolder(), func(id string) error {
			return w.hub.selectTab(ctx, slug, id)
		})
	} else {
		id, err = w.windows.OpenGallery(slug, req.GetFolder())
	}
	if err != nil {
		return nil, err
	}
	return &qroutonv1.WindowServiceOpenGalleryResponse{WindowId: id}, nil
}

type viewAim struct {
	line  int32
	focus uint32
}

// A tab's content is shared, but only the caller asked to scroll to a line.
func (v *viewState) aimDocument(id string, doc *qroutonv1.Document) *qroutonv1.Document {
	if v == nil {
		return doc
	}
	if aim, ok := v.aims[id]; ok {
		doc = proto.CloneOf(doc)
		doc.Line, doc.To, doc.Focus = aim.line, aim.line, aim.focus
	}
	return doc
}

func (h *Hub) selectTab(ctx context.Context, slug, id string) error {
	return h.showTab(ctx, slug, id, 0, nil)
}

// Aim and select together, so a client loading the selected tab cannot
// read the old position. The other views keep their own positions. A client
// between streams finds its choice waiting when it comes back.
func (h *Hub) showTab(ctx context.Context, slug, id string, line int32, doc *qroutonv1.Document) error {
	if doc != nil {
		validStrings(doc.ProtoReflect())
	}
	h.mu.Lock()
	defer h.mu.Unlock()
	known := h.byID[clientID(ctx)]
	if known == nil || !known.view {
		return ErrNoStream
	}
	tabs := h.cachedTabs[slug]
	if !hasTab(tabs, id) {
		return core.ErrNotFound
	}
	if known.selected == nil {
		known.selected = map[string]tabChoice{}
	}
	known.selected[slug] = tabChoice{id: id, after: h.choices[slug]}
	if doc != nil {
		if known.aims == nil {
			known.aims = map[string]viewAim{}
		}
		known.aims[id] = viewAim{line: line, focus: max(known.aims[id].focus, doc.GetFocus()) + 1}
	}
	sub := h.subs[clientID(ctx)]
	if sub == nil || sub.slug != slug {
		return nil
	}
	if doc != nil {
		content := &qroutonv1.WindowContent{Id: id, Document: sub.aimDocument(id, doc)}
		h.deliverLocked(sub, &qroutonv1.Event{Payload: &qroutonv1.Event_WindowContent{WindowContent: content}})
	}
	h.deliverLocked(sub, &qroutonv1.Event{Payload: &qroutonv1.Event_WindowsOpened{WindowsOpened: sub.tabs(tabs, h.choices[slug])}})
	return nil
}

func (w *windowService) Select(ctx context.Context, req *qroutonv1.WindowServiceSelectRequest) (*qroutonv1.WindowServiceSelectResponse, error) {
	if w.hub.isView(ctx) {
		return &qroutonv1.WindowServiceSelectResponse{}, w.hub.selectTab(ctx, req.GetSession(), req.GetWindowId())
	}
	return &qroutonv1.WindowServiceSelectResponse{}, w.windows.Select(req.GetSession(), req.GetWindowId())
}

func (w *windowService) Reorder(_ context.Context, req *qroutonv1.WindowServiceReorderRequest) (*qroutonv1.WindowServiceReorderResponse, error) {
	return &qroutonv1.WindowServiceReorderResponse{}, w.windows.Reorder(req.GetSession(), req.GetWindowId(), int(req.GetTo()))
}

func (w *windowService) Content(ctx context.Context, req *qroutonv1.WindowServiceContentRequest) (*qroutonv1.WindowServiceContentResponse, error) {
	doc, err := w.windows.Content(req.GetWindowId())
	if err != nil {
		return nil, err
	}
	content := document(doc)
	w.hub.mu.Lock()
	if known := w.hub.byID[clientID(ctx)]; known != nil {
		content = known.aimDocument(req.GetWindowId(), content)
	}
	w.hub.mu.Unlock()
	return &qroutonv1.WindowServiceContentResponse{Document: content}, nil
}

func (w *windowService) RenderDiagrams(_ context.Context, req *qroutonv1.WindowServiceRenderDiagramsRequest) (*qroutonv1.WindowServiceRenderDiagramsResponse, error) {
	drawn, err := w.windows.RenderDiagrams(req.GetWindowId(), req.GetRequest())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.WindowServiceRenderDiagramsResponse{Diagrams: each(drawn, renderedDiagram)}, nil
}

func (w *windowService) ReportViewport(_ context.Context, req *qroutonv1.WindowServiceReportViewportRequest) (*qroutonv1.WindowServiceReportViewportResponse, error) {
	return &qroutonv1.WindowServiceReportViewportResponse{}, w.windows.ReportViewport(req.GetWindowId(), viewportReport(req.GetReport()))
}

func (w *windowService) Close(_ context.Context, req *qroutonv1.WindowServiceCloseRequest) (*qroutonv1.WindowServiceCloseResponse, error) {
	return &qroutonv1.WindowServiceCloseResponse{}, w.windows.Close(req.GetWindowId())
}

func (w *windowService) Surfaces(ctx context.Context, req *qroutonv1.WindowServiceSurfacesRequest) (*qroutonv1.WindowServiceSurfacesResponse, error) {
	tabs := w.windows.Surfaces(req.GetSession())
	return &qroutonv1.WindowServiceSurfacesResponse{Surfaces: w.hub.projectTabs(ctx, surfaces(tabs), tabs.Choice)}, nil
}

func (w *windowService) FocusAsset(ctx context.Context, req *qroutonv1.WindowServiceFocusAssetRequest) (*qroutonv1.WindowServiceFocusAssetResponse, error) {
	view, focus := w.hub.isView(ctx), w.windows.FocusAsset
	if view {
		focus = w.windows.FocusAssetInView
	}
	selection, err := focus(req.GetSession(), req.GetWindowId(), int(req.GetIndex()))
	if err != nil {
		return nil, err
	}
	if view {
		if err := w.hub.selectTab(ctx, req.GetSession(), req.GetWindowId()); err != nil {
			return nil, err
		}
	}
	return &qroutonv1.WindowServiceFocusAssetResponse{Selection: assetSelection(selection)}, nil
}

func (w *windowService) SaveAnswers(_ context.Context, req *qroutonv1.WindowServiceSaveAnswersRequest) (*qroutonv1.WindowServiceSaveAnswersResponse, error) {
	hash, err := w.windows.SaveAnswers(req.GetWindowId(), req.GetHash(), req.GetText())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.WindowServiceSaveAnswersResponse{Hash: hash}, nil
}

func (w *windowService) SendSpecAnswers(ctx context.Context, req *qroutonv1.WindowServiceSendSpecAnswersRequest) (*qroutonv1.WindowServiceSendSpecAnswersResponse, error) {
	return &qroutonv1.WindowServiceSendSpecAnswersResponse{}, w.windows.SendSpecAnswers(req.GetWindowId(), w.terminals.fixedLine(ctx, req))
}

func (w *windowService) SendAuditTriage(ctx context.Context, req *qroutonv1.WindowServiceSendAuditTriageRequest) (*qroutonv1.WindowServiceSendAuditTriageResponse, error) {
	return &qroutonv1.WindowServiceSendAuditTriageResponse{}, w.windows.SendAuditTriage(req.GetWindowId(), w.terminals.fixedLine(ctx, req))
}

func (w *windowService) SendTodoUpdate(ctx context.Context, req *qroutonv1.WindowServiceSendTodoUpdateRequest) (*qroutonv1.WindowServiceSendTodoUpdateResponse, error) {
	return &qroutonv1.WindowServiceSendTodoUpdateResponse{}, w.windows.SendTodoUpdate(req.GetWindowId(), w.terminals.fixedLine(ctx, req))
}
