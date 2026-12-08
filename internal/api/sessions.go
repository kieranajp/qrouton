package api

import (
	"context"
	"fmt"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"google.golang.org/protobuf/encoding/protojson"
)

type sessionService struct {
	qroutonv1.UnimplementedSessionServiceServer
	sessions *core.Sessions
	assembly *core.Assembly
}

func (s *sessionService) Show(_ context.Context, req *qroutonv1.SessionServiceShowRequest) (*qroutonv1.SessionServiceShowResponse, error) {
	return &qroutonv1.SessionServiceShowResponse{}, s.sessions.Show(req.GetSlug())
}

func (s *sessionService) Reload(_ context.Context, req *qroutonv1.SessionServiceReloadRequest) (*qroutonv1.SessionServiceReloadResponse, error) {
	return &qroutonv1.SessionServiceReloadResponse{}, s.sessions.Reload(req.GetSlug())
}

func (s *sessionService) Unload(_ context.Context, req *qroutonv1.SessionServiceUnloadRequest) (*qroutonv1.SessionServiceUnloadResponse, error) {
	return &qroutonv1.SessionServiceUnloadResponse{}, s.sessions.Unload(req.GetSlug())
}

func (s *sessionService) ShowDashboard(context.Context, *qroutonv1.SessionServiceShowDashboardRequest) (*qroutonv1.SessionServiceShowDashboardResponse, error) {
	s.sessions.ShowDashboard()
	return &qroutonv1.SessionServiceShowDashboardResponse{}, nil
}

// SwitchProfile runs to the end even when its caller goes, since a drain half
// done leaves the session stopped. Close waits for it.
func (s *sessionService) SwitchProfile(_ context.Context, req *qroutonv1.SessionServiceSwitchProfileRequest) (*qroutonv1.SessionServiceSwitchProfileResponse, error) {
	return &qroutonv1.SessionServiceSwitchProfileResponse{}, s.sessions.SwitchProfile(req.GetSlug(), req.GetProfile())
}

func (s *sessionService) Reorder(_ context.Context, req *qroutonv1.SessionServiceReorderRequest) (*qroutonv1.SessionServiceReorderResponse, error) {
	return &qroutonv1.SessionServiceReorderResponse{}, s.sessions.Reorder(req.GetSlug(), req.GetTargetSlug())
}

func (s *sessionService) CycleSticker(_ context.Context, req *qroutonv1.SessionServiceCycleStickerRequest) (*qroutonv1.SessionServiceCycleStickerResponse, error) {
	sticker, err := s.sessions.CycleSticker(req.GetSlug())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.SessionServiceCycleStickerResponse{Sticker: string(sticker)}, nil
}

func (s *sessionService) Reveal(_ context.Context, req *qroutonv1.SessionServiceRevealRequest) (*qroutonv1.SessionServiceRevealResponse, error) {
	return &qroutonv1.SessionServiceRevealResponse{}, s.sessions.Reveal(req.GetSlug())
}

func (s *sessionService) RevealPath(_ context.Context, req *qroutonv1.SessionServiceRevealPathRequest) (*qroutonv1.SessionServiceRevealPathResponse, error) {
	return &qroutonv1.SessionServiceRevealPathResponse{}, s.sessions.RevealPath(req.GetSlug(), req.GetPath())
}

func (s *sessionService) CopyAsset(_ context.Context, req *qroutonv1.SessionServiceCopyAssetRequest) (*qroutonv1.SessionServiceCopyAssetResponse, error) {
	return &qroutonv1.SessionServiceCopyAssetResponse{}, s.sessions.CopyAsset(req.GetSlug(), req.GetPath())
}

func (s *sessionService) Uncommitted(_ context.Context, req *qroutonv1.SessionServiceUncommittedRequest) (*qroutonv1.SessionServiceUncommittedResponse, error) {
	dirty, err := s.sessions.Uncommitted(req.GetSlug())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.SessionServiceUncommittedResponse{Repositories: dirty}, nil
}

func (s *sessionService) Cleanup(_ context.Context, req *qroutonv1.SessionServiceCleanupRequest) (*qroutonv1.SessionServiceCleanupResponse, error) {
	return &qroutonv1.SessionServiceCleanupResponse{}, s.sessions.Cleanup(req.GetSlug())
}

func (s *sessionService) Start(ctx context.Context, req *qroutonv1.SessionServiceStartRequest) (*qroutonv1.SessionServiceStartResponse, error) {
	in, err := startRequest(req)
	if err != nil {
		return nil, err
	}
	started, err := s.assembly.Start(ctx, in)
	if err != nil {
		return nil, err
	}
	return &qroutonv1.SessionServiceStartResponse{Session: started.Slug, Name: started.Name, Branch: started.Branch}, nil
}

func startRequest(req *qroutonv1.SessionServiceStartRequest) (core.StartRequest, error) {
	in := core.StartRequest{Repo: req.GetRepo(), Path: req.GetPath(), Commit: req.GetCommit(), Prompt: req.GetPrompt(), Branch: req.GetBranch(), Name: req.GetName()}
	if req.GetContext() != nil {
		data, err := protojson.Marshal(req.GetContext())
		if err != nil {
			return core.StartRequest{}, fmt.Errorf("%w: %w", core.ErrInvalidStart, err)
		}
		in.Context = data
	}
	return in, nil
}
