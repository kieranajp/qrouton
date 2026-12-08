package api

import (
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/session"
)

func repositoryRefresh(e core.RefreshEvent) *qroutonv1.RepositoryRefresh {
	return &qroutonv1.RepositoryRefresh{
		Generation: int32(e.Generation),
		Owner:      e.Owner,
		State:      e.State,
		Repos:      each(e.Repos, repository),
		Error:      e.Error,
	}
}

func repository(r github.Repo) *qroutonv1.Repository {
	return &qroutonv1.Repository{Name: r.Name, Org: r.Org, SshUrl: r.SSHURL, DefaultBranch: r.DefaultBranch, PushedAt: timestamp(r.PushedAt)}
}

func assemblyProgress(e core.ProgressEvent) *qroutonv1.AssemblyProgress {
	return &qroutonv1.AssemblyProgress{
		Session: e.Session,
		Step:    e.Step,
		Status:  e.Status,
		Repo:    e.Repo,
		Role:    e.Role,
		Phase:   e.Phase,
		Percent: int32(e.Percent),
		Error:   e.Error,
	}
}

func repoSelection(s session.RepoSelection) *qroutonv1.RepoSelection {
	return &qroutonv1.RepoSelection{Repo: repository(s.Repo), Role: string(s.Role), Base: s.Base}
}

func draftProblem(p assembly.Problem) *qroutonv1.DraftProblem {
	return &qroutonv1.DraftProblem{Field: string(p.Field), Message: p.Message}
}

func runner(r assembly.Runner) *qroutonv1.Runner {
	return &qroutonv1.Runner{Id: r.ID, Label: r.Label, Profile: r.Profile, ProfileLabel: r.ProfileLabel, Installed: r.Installed}
}
