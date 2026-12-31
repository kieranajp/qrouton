package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

type firstRunService struct {
	qroutonv1.UnimplementedFirstRunServiceServer
	firstRun *core.FirstRun
}

func (f *firstRunService) Login(ctx context.Context, _ *qroutonv1.FirstRunServiceLoginRequest) (*qroutonv1.FirstRunServiceLoginResponse, error) {
	return &qroutonv1.FirstRunServiceLoginResponse{Login: f.firstRun.Login(ctx)}, nil
}

func (f *firstRunService) Accounts(ctx context.Context, _ *qroutonv1.FirstRunServiceAccountsRequest) (*qroutonv1.FirstRunServiceAccountsResponse, error) {
	return f.firstRun.Accounts(ctx)
}

func (f *firstRunService) ThoughtsDefault(_ context.Context, req *qroutonv1.FirstRunServiceThoughtsDefaultRequest) (*qroutonv1.FirstRunServiceThoughtsDefaultResponse, error) {
	return &qroutonv1.FirstRunServiceThoughtsDefaultResponse{Thoughts: f.firstRun.ThoughtsDefault(req.GetRoot())}, nil
}

func (f *firstRunService) Save(_ context.Context, req *qroutonv1.FirstRunServiceSaveRequest) (*qroutonv1.FirstRunServiceSaveResponse, error) {
	result, err := f.firstRun.Save(req.GetInput())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.FirstRunServiceSaveResponse{Result: result}, nil
}
