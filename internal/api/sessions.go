package api

import (
	"context"
	"fmt"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/session"
	"google.golang.org/protobuf/encoding/protojson"
)

type sessionService struct {
	qroutonv1.UnimplementedSessionServiceServer
	remote   *Remote
	sessions *core.Sessions
	assembly *core.Assembly
}

func (s *sessionService) Show(ctx context.Context, req *qroutonv1.SessionServiceShowRequest) (*qroutonv1.SessionServiceShowResponse, error) {
	return &qroutonv1.SessionServiceShowResponse{}, s.sessions.ShowFor(req.GetSlug(), s.remote.hub.present(ctx))
}

func (s *sessionService) Reload(ctx context.Context, req *qroutonv1.SessionServiceReloadRequest) (*qroutonv1.SessionServiceReloadResponse, error) {
	return &qroutonv1.SessionServiceReloadResponse{}, s.sessions.ReloadFor(req.GetSlug(), s.remote.hub.present(ctx))
}

func (s *sessionService) Unload(_ context.Context, req *qroutonv1.SessionServiceUnloadRequest) (*qroutonv1.SessionServiceUnloadResponse, error) {
	return &qroutonv1.SessionServiceUnloadResponse{}, s.sessions.Unload(req.GetSlug())
}

func (s *sessionService) ShowDashboard(ctx context.Context, _ *qroutonv1.SessionServiceShowDashboardRequest) (*qroutonv1.SessionServiceShowDashboardResponse, error) {
	if view := s.remote.hub.present(ctx); view != nil {
		view(nil)
		s.sessions.Touch()
	} else {
		s.sessions.ShowDashboard()
	}
	return &qroutonv1.SessionServiceShowDashboardResponse{}, nil
}

// SwitchProfile runs to the end even when its caller goes, since a drain half
// done leaves the session stopped. Close waits for it.
func (s *sessionService) SwitchProfile(ctx context.Context, req *qroutonv1.SessionServiceSwitchProfileRequest) (*qroutonv1.SessionServiceSwitchProfileResponse, error) {
	return &qroutonv1.SessionServiceSwitchProfileResponse{}, s.sessions.SwitchProfileFor(req.GetSlug(), req.GetProfile(), s.remote.hub.present(ctx))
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

func (s *sessionService) Reveal(ctx context.Context, req *qroutonv1.SessionServiceRevealRequest) (*qroutonv1.SessionServiceRevealResponse, error) {
	return &qroutonv1.SessionServiceRevealResponse{}, s.sessions.Reveal(s.remote.caller(ctx), req.GetSlug())
}

func (s *sessionService) RevealPath(ctx context.Context, req *qroutonv1.SessionServiceRevealPathRequest) (*qroutonv1.SessionServiceRevealPathResponse, error) {
	return &qroutonv1.SessionServiceRevealPathResponse{}, s.sessions.RevealPath(s.remote.caller(ctx), req.GetSlug(), req.GetPath())
}

func (s *sessionService) CopyAsset(ctx context.Context, req *qroutonv1.SessionServiceCopyAssetRequest) (*qroutonv1.SessionServiceCopyAssetResponse, error) {
	return &qroutonv1.SessionServiceCopyAssetResponse{}, s.sessions.CopyAsset(s.remote.caller(ctx), req.GetSlug(), req.GetPath())
}

func (s *sessionService) Uncommitted(ctx context.Context, req *qroutonv1.SessionServiceUncommittedRequest) (*qroutonv1.SessionServiceUncommittedResponse, error) {
	if !req.GetFiles() {
		dirty, err := s.sessions.Uncommitted(req.GetSlug())
		if err != nil {
			return nil, err
		}
		return &qroutonv1.SessionServiceUncommittedResponse{Repositories: dirty}, nil
	}
	found, err := s.sessions.Changes(ctx, req.GetSlug())
	if err != nil {
		return nil, err
	}
	reply := &qroutonv1.SessionServiceUncommittedResponse{State: found.State, Unchecked: found.Unchecked}
	for _, repo := range found.Repos {
		reply.Repositories = append(reply.Repositories, repo.Name)
		reply.Changes = append(reply.Changes, &qroutonv1.UncommittedRepository{
			Name: repo.Name, Total: int32(repo.Total), Files: each(repo.Files, uncommittedFile),
		})
	}
	return reply, nil
}

func uncommittedFile(file session.UncommittedFile) *qroutonv1.UncommittedFile {
	return &qroutonv1.UncommittedFile{Path: file.Path, State: string(file.State)}
}

// Cleanup runs to the end even when its caller goes, as a session half deleted
// helps nobody.
func (s *sessionService) Cleanup(_ context.Context, req *qroutonv1.SessionServiceCleanupRequest) (*qroutonv1.SessionServiceCleanupResponse, error) {
	confirmed := core.Confirmed{State: req.GetState(), Unchecked: req.GetUnchecked()}
	if confirmed == (core.Confirmed{}) {
		return nil, core.ErrCleanupUnconfirmed
	}
	return &qroutonv1.SessionServiceCleanupResponse{}, s.sessions.CleanupConfirmed(req.GetSlug(), confirmed)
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
	in := core.StartRequest{Repo: req.GetRepo(), Path: req.GetPath(), Commit: req.GetCommit(), Prompt: req.GetPrompt(),
		Branch: req.GetBranch(), Name: req.GetName(), Tag: req.GetTag(), Via: session.StartViaAPI}
	if req.GetContext() != nil {
		data, err := protojson.Marshal(req.GetContext())
		if err != nil {
			return core.StartRequest{}, fmt.Errorf("%w: %w", core.ErrInvalidStart, err)
		}
		in.Context = data
	}
	return in, nil
}
