package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

type repositoryService struct {
	qroutonv1.UnimplementedRepositoryServiceServer
	repos *core.Repositories
	orgs  *core.Orgs
}

func (r *repositoryService) Cached(context.Context, *qroutonv1.RepositoryServiceCachedRequest) (*qroutonv1.RepositoryServiceCachedResponse, error) {
	return &qroutonv1.RepositoryServiceCachedResponse{Repos: each(r.repos.Cached(), repository)}, nil
}

func (r *repositoryService) Select(_ context.Context, req *qroutonv1.RepositoryServiceSelectRequest) (*qroutonv1.RepositoryServiceSelectResponse, error) {
	return &qroutonv1.RepositoryServiceSelectResponse{Selections: each(r.repos.Select(req.GetPicks()), repoSelection)}, nil
}

func (r *repositoryService) Branches(ctx context.Context, req *qroutonv1.RepositoryServiceBranchesRequest) (*qroutonv1.RepositoryServiceBranchesResponse, error) {
	return &qroutonv1.RepositoryServiceBranchesResponse{Branches: r.repos.Branches(ctx, req.GetId())}, nil
}

func (r *repositoryService) Refresh(context.Context, *qroutonv1.RepositoryServiceRefreshRequest) (*qroutonv1.RepositoryServiceRefreshResponse, error) {
	return &qroutonv1.RepositoryServiceRefreshResponse{Generation: int32(r.repos.Refresh())}, nil
}

func (r *repositoryService) ListOrgs(context.Context, *qroutonv1.RepositoryServiceListOrgsRequest) (*qroutonv1.RepositoryServiceListOrgsResponse, error) {
	return &qroutonv1.RepositoryServiceListOrgsResponse{Orgs: r.orgs.List()}, nil
}
