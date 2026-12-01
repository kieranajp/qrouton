package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

type chromeService struct {
	qroutonv1.UnimplementedChromeServiceServer
	chrome *core.Chrome
}

func (c *chromeService) AgentTree(_ context.Context, req *qroutonv1.ChromeServiceAgentTreeRequest) (*qroutonv1.ChromeServiceAgentTreeResponse, error) {
	return &qroutonv1.ChromeServiceAgentTreeResponse{Tree: agentTree(c.chrome.AgentTree(req.GetSlug()))}, nil
}

func (c *chromeService) Snapshot(context.Context, *qroutonv1.ChromeServiceSnapshotRequest) (*qroutonv1.ChromeServiceSnapshotResponse, error) {
	return &qroutonv1.ChromeServiceSnapshotResponse{Fields: chromeFields(c.chrome.Snapshot())}, nil
}
