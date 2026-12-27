package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

type pickerService struct {
	qroutonv1.UnimplementedPickerServiceServer
	picker *core.Picker
	hub    *Hub
}

func (p *pickerService) Escalate(_ context.Context, req *qroutonv1.PickerServiceEscalateRequest) (*qroutonv1.PickerServiceEscalateResponse, error) {
	return &qroutonv1.PickerServiceEscalateResponse{}, p.picker.Escalate(req.GetSlug())
}

func (p *pickerService) Load(_ context.Context, req *qroutonv1.PickerServiceLoadRequest) (*qroutonv1.PickerServiceLoadResponse, error) {
	fields, err := p.picker.Load(req.GetSlug())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.PickerServiceLoadResponse{Fields: fields}, nil
}

// Confirm is the one handler whose caller's context ends its work: an add stops
// when the page's call does, or when Close cancels the call.
func (p *pickerService) Confirm(ctx context.Context, req *qroutonv1.PickerServiceConfirmRequest) (*qroutonv1.PickerServiceConfirmResponse, error) {
	p.hub.mu.Lock()
	client := p.hub.byID[clientID(ctx)]
	p.hub.mu.Unlock()
	return &qroutonv1.PickerServiceConfirmResponse{}, p.picker.ConfirmFor(ctx, req.GetSlug(), req.GetRequestId(), req.GetInput(), client != nil && client.name == "qrouton-gpui")
}

func (p *pickerService) Cancel(_ context.Context, req *qroutonv1.PickerServiceCancelRequest) (*qroutonv1.PickerServiceCancelResponse, error) {
	return &qroutonv1.PickerServiceCancelResponse{}, p.picker.Cancel(req.GetSlug(), req.GetRequestId())
}

func (p *pickerService) Abort(_ context.Context, req *qroutonv1.PickerServiceAbortRequest) (*qroutonv1.PickerServiceAbortResponse, error) {
	running, err := p.picker.Abort(req.GetSlug())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.PickerServiceAbortResponse{Running: running}, nil
}
