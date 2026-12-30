package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

type updateService struct {
	qroutonv1.UnimplementedUpdateServiceServer
	updates *core.Updates
}

func (u *updateService) State(context.Context, *qroutonv1.UpdateServiceStateRequest) (*qroutonv1.UpdateServiceStateResponse, error) {
	return &qroutonv1.UpdateServiceStateResponse{State: updateState(u.updates.State())}, nil
}

func updateState(s core.UpdateState) *qroutonv1.UpdateState {
	state := &qroutonv1.UpdateState{Running: s.Running, Installed: s.Installed, Problem: s.Problem, Restarting: s.Restarting}
	if s.Release.Version != "" {
		state.Release = &qroutonv1.Release{Version: s.Release.Version, Url: s.Release.URL, Command: s.Release.Command}
	}
	return state
}
