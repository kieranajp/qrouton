package core

import (
	"context"
	"net/http"
	"path/filepath"
	"strings"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/github"
)

type FirstRun struct {
	cfg         *config.Config
	touch       func()
	relaunch    func() error
	applyHost   func() error
	quit        func()
	pinnedRoot  string
	reconfigure func(*config.Config) error
	onWelcomed  func()
	githubAPI   *http.Client
}

func newFirstRun(cfg *config.Config, touch func(), relaunch func() error, quit func(),
	reconfigure func(*config.Config) error) *FirstRun {
	return &FirstRun{cfg: cfg, touch: touch, relaunch: relaunch, quit: quit, pinnedRoot: pinnedFileRoot(),
		reconfigure: reconfigure, githubAPI: http.DefaultClient}
}

// Login is the GitHub account the owners screen names. No account is an answer
// rather than an error: the screen has a sentence for it, and a wrong or absent
// account is exactly how the owners silently fail to resolve.
func (f *FirstRun) Login(ctx context.Context) string {
	_ = environ.Settle(ctx)
	ctx, cancel := context.WithTimeout(ctx, loginTimeout)
	defer cancel()
	token, err := github.TokenContext(ctx)
	if err != nil {
		return ""
	}
	login, err := github.AuthenticatedLogin(ctx, f.githubAPI, token)
	if err != nil {
		return ""
	}
	return login
}

// Accounts are the owners the signed-in account can pick from. Every failure is
// an error, so the screen never mistakes one for having none.
func (f *FirstRun) Accounts(ctx context.Context) (*qroutonv1.FirstRunServiceAccountsResponse, error) {
	_ = environ.Settle(ctx)
	ctx, cancel := context.WithTimeout(ctx, loginTimeout)
	defer cancel()
	token, err := github.TokenContext(ctx)
	if err != nil {
		return nil, err
	}
	login, accounts, err := github.Accounts(ctx, f.githubAPI, token)
	if err != nil {
		return nil, err
	}
	out := &qroutonv1.FirstRunServiceAccountsResponse{Login: login}
	for _, a := range accounts {
		out.Accounts = append(out.Accounts, &qroutonv1.FirstRunAccount{Name: a.Name, Repositories: int32(a.Repositories), Names: a.Names})
	}
	return out, nil
}

func (f *FirstRun) ThoughtsDefault(root string) string {
	root = strings.TrimSpace(root)
	if root == "" {
		return ""
	}
	return config.DefaultThoughtsRoot(config.ExpandHome(root))
}

// Save writes both answers and the welcomed marker together, then either drops
// the gate or replaces the workbench. The marker reaches the live pointer only
// when this process is carrying on, so a failed relaunch leaves the gate up
// rather than a workbench on the old root.
func (f *FirstRun) Save(in *qroutonv1.FirstRunInput) (*qroutonv1.FirstRunResult, error) {
	orgs, root, expanded, err := validateOwnersAndRoot(in.GetOrgs(), in.GetRoot())
	if err != nil {
		return nil, err
	}
	if err := createSettingsRoot(expanded); err != nil {
		return nil, err
	}
	thoughts := strings.TrimSpace(in.GetThoughts())
	if filepath.Clean(config.ExpandHome(thoughts)) == config.DefaultThoughtsRoot(expanded) {
		thoughts = ""
	}
	changed := false
	err = f.cfg.Transact(func(current *config.Config) error {
		next, live, restart, err := stageConfig(current, f.pinnedRoot, false, func(next, live *config.Config) error {
			next.Orgs, next.Root, next.Welcomed = orgs, root, true
			next.Thoughts.Default = thoughts
			if !config.OrgsOverridden() {
				live.Orgs = orgs
			}
			live.Welcomed = true
			live.Thoughts.Default = config.ExpandHome(thoughts)
			return nil
		})
		if err != nil {
			return err
		}
		changed = restart
		if err := config.CheckThoughts(next); err != nil {
			return settingsRefused(settingsFieldThoughts, err)
		}
		if !changed {
			if err := checkLiveThoughts(live); err != nil {
				return err
			}
			return commitLive(f.cfg, current, next, live, f.reconfigure)
		}
		if err := config.Save(next); err != nil {
			return err
		}
		if f.applyHost != nil {
			return f.applyHost()
		}
		if f.relaunch == nil || f.quit == nil {
			return ErrNoRelaunch
		}
		return f.relaunch()
	})
	if err != nil {
		return nil, err
	}

	if !changed {
		// Without the touch the overlay stays up until the next chrome tick.
		f.touch()
		if f.onWelcomed != nil {
			f.onWelcomed()
		}
		return &qroutonv1.FirstRunResult{}, nil
	}

	if f.applyHost == nil {
		f.quit()
	}
	return &qroutonv1.FirstRunResult{Relaunching: true}, nil
}
