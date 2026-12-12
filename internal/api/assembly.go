package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

type assemblyService struct {
	hub *Hub
	qroutonv1.UnimplementedAssemblyServiceServer
	assembly *core.Assembly
}

func (a *assemblyService) Prefixes(context.Context, *qroutonv1.AssemblyServicePrefixesRequest) (*qroutonv1.AssemblyServicePrefixesResponse, error) {
	return &qroutonv1.AssemblyServicePrefixesResponse{Prefixes: a.assembly.Prefixes()}, nil
}

func (a *assemblyService) Runners(context.Context, *qroutonv1.AssemblyServiceRunnersRequest) (*qroutonv1.AssemblyServiceRunnersResponse, error) {
	runners, err := a.assembly.Runners()
	if err != nil {
		return nil, err
	}
	return &qroutonv1.AssemblyServiceRunnersResponse{Runners: each(runners, runner)}, nil
}

func (a *assemblyService) Check(_ context.Context, req *qroutonv1.AssemblyServiceCheckRequest) (*qroutonv1.AssemblyServiceCheckResponse, error) {
	return &qroutonv1.AssemblyServiceCheckResponse{Problems: each(a.assembly.Check(req.GetDraft()), draftProblem)}, nil
}

func (a *assemblyService) CheckSlug(_ context.Context, req *qroutonv1.AssemblyServiceCheckSlugRequest) (*qroutonv1.AssemblyServiceCheckSlugResponse, error) {
	return &qroutonv1.AssemblyServiceCheckSlugResponse{Problems: each(a.assembly.CheckSlug(req.GetDraft()), draftProblem)}, nil
}

func (a *assemblyService) Preview(_ context.Context, req *qroutonv1.AssemblyServicePreviewRequest) (*qroutonv1.AssemblyServicePreviewResponse, error) {
	return &qroutonv1.AssemblyServicePreviewResponse{Branch: a.assembly.Preview(req.GetDraft())}, nil
}

func (a *assemblyService) Fetch(ctx context.Context, req *qroutonv1.AssemblyServiceFetchRequest) (*qroutonv1.AssemblyServiceFetchResponse, error) {
	ticket, err := a.assembly.Fetch(ctx, req.GetUrl())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.AssemblyServiceFetchResponse{Ticket: ticket}, nil
}

func (a *assemblyService) Pending(context.Context, *qroutonv1.AssemblyServicePendingRequest) (*qroutonv1.AssemblyServicePendingResponse, error) {
	return &qroutonv1.AssemblyServicePendingResponse{Ticket: a.assembly.Pending()}, nil
}

func (a *assemblyService) Begin(context.Context, *qroutonv1.AssemblyServiceBeginRequest) (*qroutonv1.AssemblyServiceBeginResponse, error) {
	return &qroutonv1.AssemblyServiceBeginResponse{Seed: a.assembly.Begin()}, nil
}

func (a *assemblyService) End(_ context.Context, req *qroutonv1.AssemblyServiceEndRequest) (*qroutonv1.AssemblyServiceEndResponse, error) {
	a.assembly.End(req.GetGeneration())
	return &qroutonv1.AssemblyServiceEndResponse{}, nil
}

// Create ignores its caller's context: a clone runs on the core's, and Close
// cancels it before it waits for this handler.
func (a *assemblyService) Create(ctx context.Context, req *qroutonv1.AssemblyServiceCreateRequest) (*qroutonv1.AssemblyServiceCreateResponse, error) {
	return &qroutonv1.AssemblyServiceCreateResponse{}, a.assembly.CreateFor(req.GetDraft(), a.hub.present(ctx))
}
