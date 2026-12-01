package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

type dashboardService struct {
	qroutonv1.UnimplementedDashboardServiceServer
	dashboard *core.Dashboard
}

func (d *dashboardService) Snapshot(context.Context, *qroutonv1.DashboardServiceSnapshotRequest) (*qroutonv1.DashboardServiceSnapshotResponse, error) {
	return &qroutonv1.DashboardServiceSnapshotResponse{Status: dashboardStatus(d.dashboard.Snapshot())}, nil
}

func (d *dashboardService) Refresh(context.Context, *qroutonv1.DashboardServiceRefreshRequest) (*qroutonv1.DashboardServiceRefreshResponse, error) {
	d.dashboard.Refresh()
	return &qroutonv1.DashboardServiceRefreshResponse{}, nil
}
