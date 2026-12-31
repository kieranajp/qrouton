package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/placement"
)

type placementService struct {
	qroutonv1.UnimplementedPlacementServiceServer
	placement *core.Placement
}

func (p *placementService) Check(context.Context, *qroutonv1.PlacementServiceCheckRequest) (*qroutonv1.PlacementServiceCheckResponse, error) {
	return &qroutonv1.PlacementServiceCheckResponse{}, p.placement.Check()
}

func (p *placementService) Report(context.Context, *qroutonv1.PlacementServiceReportRequest) (*qroutonv1.PlacementServiceReportResponse, error) {
	return &qroutonv1.PlacementServiceReportResponse{View: p.placement.Report()}, nil
}

func (p *placementService) Move(_ context.Context, req *qroutonv1.PlacementServiceMoveRequest) (*qroutonv1.PlacementServiceMoveResponse, error) {
	return &qroutonv1.PlacementServiceMoveResponse{Outcomes: each(p.placement.Move(req.GetSlugs()), placementOutcome)}, nil
}

func (p *placementService) Close(context.Context, *qroutonv1.PlacementServiceCloseRequest) (*qroutonv1.PlacementServiceCloseResponse, error) {
	return &qroutonv1.PlacementServiceCloseResponse{}, p.placement.Close()
}

func placementOutcome(o placement.Outcome) *qroutonv1.PlacementOutcome {
	return &qroutonv1.PlacementOutcome{Slug: o.Slug, Result: string(o.Result), Detail: o.Detail, BothExist: o.BothExist}
}
