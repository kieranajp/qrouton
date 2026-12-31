package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

type pickerService struct {
	qroutonv1.UnimplementedPickerServiceServer
	picker    *core.Picker
	hub       *Hub
	terminals *terminalService
}

func (p *pickerService) Load(_ context.Context, req *qroutonv1.PickerServiceLoadRequest) (*qroutonv1.PickerServiceLoadResponse, error) {
	fields, err := p.picker.Load(req.GetSlug())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.PickerServiceLoadResponse{Fields: fields}, nil
}

// Confirm is the one handler whose caller's context ends its work: an add stops
// when the window's call does, or when Close cancels the call. Switching to
// guided outlives it.
func (p *pickerService) Confirm(ctx context.Context, req *qroutonv1.PickerServiceConfirmRequest) (*qroutonv1.PickerServiceConfirmResponse, error) {
	if req.GetGuided() {
		return &qroutonv1.PickerServiceConfirmResponse{}, p.picker.SwitchToGuided(req.GetSlug(), req.GetInput(), p.terminals.checkedLine(ctx, req))
	}
	p.hub.mu.Lock()
	client := p.hub.byID[clientID(ctx)]
	p.hub.mu.Unlock()
	return &qroutonv1.PickerServiceConfirmResponse{}, p.picker.ConfirmFor(ctx, req.GetSlug(), req.GetRequestId(), req.GetInput(), client != nil && client.name == WindowClient)
}

func (p *pickerService) Cancel(_ context.Context, req *qroutonv1.PickerServiceCancelRequest) (*qroutonv1.PickerServiceCancelResponse, error) {
	if req.GetGuided() {
		return &qroutonv1.PickerServiceCancelResponse{}, p.picker.CancelSwitch(req.GetSlug())
	}
	return &qroutonv1.PickerServiceCancelResponse{}, p.picker.Cancel(req.GetSlug(), req.GetRequestId())
}
