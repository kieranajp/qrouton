package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

type profileService struct {
	hub *Hub
	qroutonv1.UnimplementedProfileServiceServer
	profiles *core.Profiles
}

func (p *profileService) View(ctx context.Context, _ *qroutonv1.ProfileServiceViewRequest) (*qroutonv1.ProfileServiceViewResponse, error) {
	view, err := p.profiles.View()
	if err != nil {
		return nil, err
	}
	if slug, ok := p.hub.target(ctx); ok {
		view.SessionShown = slug != ""
	}
	return &qroutonv1.ProfileServiceViewResponse{View: view}, nil
}

func (p *profileService) Suggest(_ context.Context, req *qroutonv1.ProfileServiceSuggestRequest) (*qroutonv1.ProfileServiceSuggestResponse, error) {
	return &qroutonv1.ProfileServiceSuggestResponse{Suggestion: p.profiles.Suggest(req.GetRunner(), req.GetLabel())}, nil
}

func (p *profileService) Add(_ context.Context, req *qroutonv1.ProfileServiceAddRequest) (*qroutonv1.ProfileServiceAddResponse, error) {
	view, err := p.profiles.Add(req.GetInput())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.ProfileServiceAddResponse{View: view}, nil
}

func (p *profileService) Rename(_ context.Context, req *qroutonv1.ProfileServiceRenameRequest) (*qroutonv1.ProfileServiceRenameResponse, error) {
	view, err := p.profiles.Rename(req.GetRunner(), req.GetId(), req.GetLabel())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.ProfileServiceRenameResponse{View: view}, nil
}

func (p *profileService) Delete(_ context.Context, req *qroutonv1.ProfileServiceDeleteRequest) (*qroutonv1.ProfileServiceDeleteResponse, error) {
	view, err := p.profiles.Delete(req.GetRunner(), req.GetId())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.ProfileServiceDeleteResponse{View: view}, nil
}

func (p *profileService) Status(ctx context.Context, _ *qroutonv1.ProfileServiceStatusRequest) (*qroutonv1.ProfileServiceStatusResponse, error) {
	statuses, err := p.profiles.Status(ctx)
	if err != nil {
		return nil, err
	}
	return &qroutonv1.ProfileServiceStatusResponse{Statuses: statuses}, nil
}

func (p *profileService) SignIn(ctx context.Context, req *qroutonv1.ProfileServiceSignInRequest) (*qroutonv1.ProfileServiceSignInResponse, error) {
	slug, view := p.hub.target(ctx)
	if req.Session != nil {
		slug = req.GetSession()
	}
	var id string
	var err error
	if view || req.Session != nil {
		id, err = p.profiles.SignInFor(slug, req.GetRunner(), req.GetId())
	} else {
		id, err = p.profiles.SignIn(req.GetRunner(), req.GetId())
	}
	if err != nil {
		return nil, err
	}
	if view {
		if err := p.hub.selectTab(ctx, slug, id); err != nil {
			return nil, err
		}
	}
	return &qroutonv1.ProfileServiceSignInResponse{WindowId: id}, nil
}
