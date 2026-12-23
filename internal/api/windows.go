package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

type windowService struct {
	qroutonv1.UnimplementedWindowServiceServer
	windows  *core.Windows
	sessions *core.Sessions
}

func (w *windowService) ListTerminals(_ context.Context, req *qroutonv1.ListTerminalsRequest) (*qroutonv1.ListTerminalsResponse, error) {
	resp := &qroutonv1.ListTerminalsResponse{}
	for _, terminal := range w.windows.Terminals(req.GetSession()) {
		listed := &qroutonv1.SessionTerminal{TerminalId: terminal.ID, Kind: terminalKind(terminal.Kind)}
		if terminal.Size != nil {
			listed.Size = &qroutonv1.TerminalSize{Cols: int32(terminal.Size.Cols), Rows: int32(terminal.Size.Rows)}
		}
		resp.Terminals = append(resp.Terminals, listed)
	}
	return resp, nil
}

// Protocol 1 clients predating session targets omit the slug, and with no
// session on screen they expect refused.
func (w *windowService) target(session *string, refused error) (string, error) {
	if session != nil {
		return *session, nil
	}
	if current := w.sessions.Current(); current != nil {
		return current.Slug(), nil
	}
	return "", refused
}

func (w *windowService) OpenShell(_ context.Context, req *qroutonv1.WindowServiceOpenShellRequest) (*qroutonv1.WindowServiceOpenShellResponse, error) {
	slug, err := w.target(req.Session, core.ErrNoShellCommand)
	if err != nil {
		return nil, err
	}
	id, err := w.windows.OpenShell(slug)
	if err != nil {
		return nil, err
	}
	return &qroutonv1.WindowServiceOpenShellResponse{WindowId: id}, nil
}

func (w *windowService) OpenDocument(_ context.Context, req *qroutonv1.WindowServiceOpenDocumentRequest) (*qroutonv1.WindowServiceOpenDocumentResponse, error) {
	if req.GetName() == "" {
		return nil, core.ErrNoDocumentName
	}
	slug, err := w.target(req.Session, core.ErrNoEditorCommand)
	if err != nil {
		return nil, err
	}
	var id string
	if req.Line == nil {
		id, err = w.windows.OpenDocument(slug, req.GetName())
	} else {
		id, err = w.openAt(slug, req.GetName(), req.GetLine())
	}
	if err != nil {
		return nil, err
	}
	return &qroutonv1.WindowServiceOpenDocumentResponse{WindowId: id}, nil
}

func (w *windowService) openAt(slug, name string, line int32) (string, error) {
	if line < 1 {
		return "", ErrInvalidLine
	}
	return w.windows.OpenDocumentAt(slug, name, int(line))
}

func (w *windowService) Select(_ context.Context, req *qroutonv1.WindowServiceSelectRequest) (*qroutonv1.WindowServiceSelectResponse, error) {
	return &qroutonv1.WindowServiceSelectResponse{}, w.windows.Select(req.GetSession(), req.GetWindowId())
}

func (w *windowService) Reorder(_ context.Context, req *qroutonv1.WindowServiceReorderRequest) (*qroutonv1.WindowServiceReorderResponse, error) {
	return &qroutonv1.WindowServiceReorderResponse{}, w.windows.Reorder(req.GetSession(), req.GetWindowId(), int(req.GetTo()))
}

func (w *windowService) Content(_ context.Context, req *qroutonv1.WindowServiceContentRequest) (*qroutonv1.WindowServiceContentResponse, error) {
	doc, err := w.windows.Content(req.GetWindowId())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.WindowServiceContentResponse{Document: document(doc)}, nil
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

func (w *windowService) Surfaces(_ context.Context, req *qroutonv1.WindowServiceSurfacesRequest) (*qroutonv1.WindowServiceSurfacesResponse, error) {
	return &qroutonv1.WindowServiceSurfacesResponse{Surfaces: surfaces(w.windows.Surfaces(req.GetSession()))}, nil
}

func (w *windowService) FocusAsset(_ context.Context, req *qroutonv1.WindowServiceFocusAssetRequest) (*qroutonv1.WindowServiceFocusAssetResponse, error) {
	selection, err := w.windows.FocusAsset(req.GetSession(), req.GetWindowId(), int(req.GetIndex()))
	if err != nil {
		return nil, err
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

func (w *windowService) SendSpecAnswers(_ context.Context, req *qroutonv1.WindowServiceSendSpecAnswersRequest) (*qroutonv1.WindowServiceSendSpecAnswersResponse, error) {
	return &qroutonv1.WindowServiceSendSpecAnswersResponse{}, w.windows.SendSpecAnswers(req.GetWindowId())
}

func (w *windowService) SendAuditTriage(_ context.Context, req *qroutonv1.WindowServiceSendAuditTriageRequest) (*qroutonv1.WindowServiceSendAuditTriageResponse, error) {
	return &qroutonv1.WindowServiceSendAuditTriageResponse{}, w.windows.SendAuditTriage(req.GetWindowId())
}

func (w *windowService) OpenDocumentAt(_ context.Context, req *qroutonv1.WindowServiceOpenDocumentAtRequest) (*qroutonv1.WindowServiceOpenDocumentAtResponse, error) {
	id, err := w.openAt(req.GetSession(), req.GetName(), req.GetLine())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.WindowServiceOpenDocumentAtResponse{WindowId: id}, nil
}

func (w *windowService) SendTodoUpdate(_ context.Context, req *qroutonv1.WindowServiceSendTodoUpdateRequest) (*qroutonv1.WindowServiceSendTodoUpdateResponse, error) {
	return &qroutonv1.WindowServiceSendTodoUpdateResponse{}, w.windows.SendTodoUpdate(req.GetWindowId())
}
