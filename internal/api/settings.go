package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
)

type settingsService struct {
	qroutonv1.UnimplementedSettingsServiceServer
	remote   *Remote
	settings *core.Settings
}

func (s *settingsService) Load(context.Context, *qroutonv1.SettingsServiceLoadRequest) (*qroutonv1.SettingsServiceLoadResponse, error) {
	return &qroutonv1.SettingsServiceLoadResponse{View: s.settings.Load()}, nil
}

func (s *settingsService) Save(_ context.Context, req *qroutonv1.SettingsServiceSaveRequest) (*qroutonv1.SettingsServiceSaveResponse, error) {
	result, err := s.settings.Save(req.GetInput())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.SettingsServiceSaveResponse{Result: result}, nil
}

func (s *settingsService) AdjustUIScale(ctx context.Context, req *qroutonv1.SettingsServiceAdjustUIScaleRequest) (*qroutonv1.SettingsServiceAdjustUIScaleResponse, error) {
	h := s.remote.hub
	h.mu.Lock()
	id := clientID(ctx)
	sub := h.subs[id]
	if known := h.byID[id]; sub == nil && known != nil && known.view {
		h.mu.Unlock()
		return nil, ErrNoStream
	}
	if sub != nil && sub.viewState != nil && !sub.follow {
		defer h.mu.Unlock()
		c := h.byID[sub.client]
		if c.scale == 0 {
			c.scale = config.UIScaleDefault
		}
		scale, err := core.NextUIScale(c.scale, req.GetAction())
		if err != nil {
			return nil, err
		}
		if scale != c.scale {
			c.scale = scale
			h.deliverLocked(sub, &qroutonv1.Event{Payload: &qroutonv1.Event_UiScale{UiScale: &qroutonv1.UIScaleChanged{Scale: int32(scale)}}})
		}
		return &qroutonv1.SettingsServiceAdjustUIScaleResponse{Scale: int32(scale)}, nil
	}
	h.mu.Unlock()
	scale, err := s.settings.AdjustUIScale(req.GetAction())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.SettingsServiceAdjustUIScaleResponse{Scale: int32(scale)}, nil
}

func (s *settingsService) GitHubStatus(ctx context.Context, _ *qroutonv1.SettingsServiceGitHubStatusRequest) (*qroutonv1.SettingsServiceGitHubStatusResponse, error) {
	return &qroutonv1.SettingsServiceGitHubStatusResponse{Status: s.settings.GitHubStatus(ctx)}, nil
}

func (s *settingsService) Relaunch(context.Context, *qroutonv1.SettingsServiceRelaunchRequest) (*qroutonv1.SettingsServiceRelaunchResponse, error) {
	return &qroutonv1.SettingsServiceRelaunchResponse{}, s.settings.Relaunch()
}

func (s *settingsService) OpenConfig(ctx context.Context, _ *qroutonv1.SettingsServiceOpenConfigRequest) (*qroutonv1.SettingsServiceOpenConfigResponse, error) {
	return &qroutonv1.SettingsServiceOpenConfigResponse{}, s.settings.OpenConfig(s.remote.caller(ctx))
}

func (s *settingsService) InstallLinear(context.Context, *qroutonv1.SettingsServiceInstallLinearRequest) (*qroutonv1.SettingsServiceInstallLinearResponse, error) {
	linear, err := s.settings.InstallLinear()
	if err != nil {
		return nil, err
	}
	return &qroutonv1.SettingsServiceInstallLinearResponse{Linear: linear}, nil
}
