package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

type chromeService struct {
	hub *Hub
	qroutonv1.UnimplementedChromeServiceServer
	chrome *core.Chrome
}

func (c *chromeService) AgentTree(_ context.Context, req *qroutonv1.ChromeServiceAgentTreeRequest) (*qroutonv1.ChromeServiceAgentTreeResponse, error) {
	return &qroutonv1.ChromeServiceAgentTreeResponse{Tree: agentTree(c.chrome.AgentTree(req.GetSlug()))}, nil
}

func (c *chromeService) Snapshot(ctx context.Context, _ *qroutonv1.ChromeServiceSnapshotRequest) (*qroutonv1.ChromeServiceSnapshotResponse, error) {
	if slug, ok := c.hub.target(ctx); ok {
		return &qroutonv1.ChromeServiceSnapshotResponse{Fields: chromeFields(c.chrome.SnapshotFor(slug))}, nil
	}
	return &qroutonv1.ChromeServiceSnapshotResponse{Fields: chromeFields(c.chrome.Snapshot())}, nil
}
