package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

type updateService struct {
	qroutonv1.UnimplementedUpdateServiceServer
	updates *core.Updates
	running func() []core.RunningSession
}

func (u *updateService) State(context.Context, *qroutonv1.UpdateServiceStateRequest) (*qroutonv1.UpdateServiceStateResponse, error) {
	return &qroutonv1.UpdateServiceStateResponse{State: updateState(u.updates.State())}, nil
}

func (u *updateService) Running(context.Context, *qroutonv1.UpdateServiceRunningRequest) (*qroutonv1.UpdateServiceRunningResponse, error) {
	reply := &qroutonv1.UpdateServiceRunningResponse{}
	for _, s := range u.running() {
		reply.Sessions = append(reply.Sessions, &qroutonv1.RunningSession{Slug: s.Slug, Agents: int32(s.Agents), Working: int32(s.Working),
			State: s.State, Shells: int32(s.Shells), Commands: s.Commands})
	}
	return reply, nil
}

func updateState(s core.UpdateState) *qroutonv1.UpdateState {
	state := &qroutonv1.UpdateState{Running: s.Running, Installed: s.Installed, Problem: s.Problem, Restarting: s.Restarting}
	if s.Release.Version != "" {
		state.Release = &qroutonv1.Release{Version: s.Release.Version, Url: s.Release.URL, Command: s.Release.Command}
	}
	return state
}
