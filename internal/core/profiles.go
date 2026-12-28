package core

import (
	"context"
	"fmt"
	"path/filepath"
	"slices"
	"strings"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// Profiles edits the runner account profiles. Every edit saves at once, since
// Sign in needs the profile's folder before the form is saved.
type Profiles struct {
	// ctx is the core's: Status stops its probes when the core ends.
	ctx          context.Context
	cfg          *config.Config
	pinnedRoot   string
	reconfigure  func(*config.Config) error
	runners      func() ([]assembly.Runner, error)
	launcher     Launcher
	sessions     *Sessions
	windows      *Windows
	environ      func() []string
	probeTimeout time.Duration
	client       WorkbenchClient
	probing      tracker
}

func newProfiles(ctx context.Context, cfg *config.Config, reconfigure func(*config.Config) error, runners func() ([]assembly.Runner, error),
	launcher Launcher, sessions *Sessions, windows *Windows, client WorkbenchClient) *Profiles {
	return &Profiles{
		ctx:          ctx,
		cfg:          cfg,
		pinnedRoot:   pinnedFileRoot(),
		reconfigure:  reconfigure,
		runners:      runners,
		launcher:     launcher,
		sessions:     sessions,
		windows:      windows,
		environ:      environ.Environ,
		probeTimeout: profileProbeTimeout,
		client:       client,
	}
}

// View lists each installed runner that has profiles, and its named profiles;
// every runner also has its default. A row is uncounted when the sessions root
// could not be read, so its sessions are no count.
func (p *Profiles) View() (*qroutonv1.ProfilesView, error) {
	runners, err := p.profiled()
	if err != nil {
		return nil, err
	}
	cfg := p.cfg.Snapshot()
	manifests, scanErr := session.Scan(cfg.Root)
	view := &qroutonv1.ProfilesView{Runners: []*qroutonv1.ProfileRunner{}, SessionShown: p.sessions.Current() != nil,
		CanChooseFolder: p.client.Supports(CapabilityChooseDirectory)}
	for _, r := range runners {
		group := &qroutonv1.ProfileRunner{Id: r.ID, Label: r.Label, Credentials: launch.CredentialsSet(r.ID, p.environ()),
			Profiles: []*qroutonv1.ProfileRow{}}
		if len(group.Credentials) > 0 {
			group.Warning = fmt.Sprintf(credentialWarningFormat, strings.Join(group.Credentials, credentialJoin), r.Label)
		}
		for _, profile := range cfg.Profiles[r.ID] {
			group.Profiles = append(group.Profiles, &qroutonv1.ProfileRow{Id: profile.ID, Label: profile.Label, Dir: profile.Dir,
				Sessions: int32(pinnedSessions(manifests, r.ID, profile.ID)), Uncounted: scanErr != nil})
		}
		view.Runners = append(view.Runners, group)
	}
	return view, nil
}

func pinnedSessions(manifests []session.Manifest, runner, profile string) int {
	n := 0
	for _, m := range manifests {
		if m.Runner == runner && m.Profile == profile {
			n++
		}
	}
	return n
}

func (p *Profiles) profiled() ([]assembly.Runner, error) {
	if p.runners == nil {
		return nil, nil
	}
	runners, err := p.runners()
	if err != nil {
		return nil, err
	}
	return slices.DeleteFunc(runners, func(r assembly.Runner) bool {
		return r.Profile != "" || !r.Installed || !launch.SupportsProfiles(r.ID)
	}), nil
}

func (p *Profiles) Suggest(runner, label string) *qroutonv1.ProfileSuggestion {
	id := session.Slugify(label)
	if id == "" {
		return &qroutonv1.ProfileSuggestion{}
	}
	return &qroutonv1.ProfileSuggestion{Id: id, Dir: launch.DefaultProfileDir(runner, id)}
}

// Add derives the id from the label, fixed for the profile's life, and creates
// its folder before saving.
func (p *Profiles) Add(in *qroutonv1.ProfileInput) (*qroutonv1.ProfilesView, error) {
	runner := in.GetRunner()
	if !launch.SupportsProfiles(runner) {
		return nil, fmt.Errorf("%w: %q", launch.ErrProfilesUnsupported, runner)
	}
	label := strings.TrimSpace(in.GetLabel())
	id := session.Slugify(label)
	if id == "" {
		return nil, ErrProfileLabel
	}
	if _, taken := p.cfg.Profile(runner, id); taken {
		return nil, fmt.Errorf(profileTakenFormat, ErrProfileTaken, id)
	}
	dir := in.GetDir()
	if dir == "" {
		dir = launch.DefaultProfileDir(runner, id)
	}
	dir = config.ExpandHome(dir)
	if !filepath.IsAbs(dir) {
		return nil, fmt.Errorf(profileFolderFormat, ErrProfileFolder, in.GetDir())
	}
	dir = filepath.Clean(dir)
	if err := launch.PrepareProfileDir(dir); err != nil {
		return nil, err
	}
	profile := config.RunnerProfile{ID: id, Label: label, Dir: dir}
	return p.save(func(profiles []config.RunnerProfile) []config.RunnerProfile {
		if indexProfile(profiles, id) >= 0 {
			return profiles
		}
		return append(profiles, profile)
	}, runner)
}

// Rename changes the label only: the id and the folder stay, so pinned
// sessions and the stored login do too.
func (p *Profiles) Rename(runner, id, label string) (*qroutonv1.ProfilesView, error) {
	label = strings.TrimSpace(label)
	if label == "" {
		return nil, ErrProfileLabel
	}
	if _, ok := p.cfg.Profile(runner, id); !ok {
		return nil, missingProfile(runner, id)
	}
	return p.save(func(profiles []config.RunnerProfile) []config.RunnerProfile {
		if at := indexProfile(profiles, id); at >= 0 {
			profiles[at].Label = label
		}
		return profiles
	}, runner)
}

// Delete forgets the profile and leaves its folder, which holds the login and
// the history of every session pinned to it.
func (p *Profiles) Delete(runner, id string) (*qroutonv1.ProfilesView, error) {
	if _, ok := p.cfg.Profile(runner, id); !ok {
		return nil, missingProfile(runner, id)
	}
	return p.save(func(profiles []config.RunnerProfile) []config.RunnerProfile {
		if at := indexProfile(profiles, id); at >= 0 {
			return slices.Delete(profiles, at, at+1)
		}
		return profiles
	}, runner)
}

func indexProfile(profiles []config.RunnerProfile, id string) int {
	return slices.IndexFunc(profiles, func(existing config.RunnerProfile) bool { return existing.ID == id })
}

// save applies edit to the runner's profiles in config.json as written and in
// the running config alike.
func (p *Profiles) save(edit func([]config.RunnerProfile) []config.RunnerProfile, runner string) (*qroutonv1.ProfilesView, error) {
	err := saveConfig(p.cfg, p.pinnedRoot, func(next, live *config.Config) error {
		for _, c := range []*config.Config{next, live} {
			profiles := edit(slices.Clone(c.Profiles[runner]))
			if c.Profiles == nil {
				c.Profiles = map[string][]config.RunnerProfile{}
			}
			c.Profiles[runner] = profiles
			if len(profiles) == 0 {
				delete(c.Profiles, runner)
			}
			if len(c.Profiles) == 0 {
				c.Profiles = nil
			}
		}
		return nil
	}, p.reconfigure, nil)
	if err != nil {
		return nil, err
	}
	return p.View()
}

// Status probes every profile of every listed runner at once, the defaults
// included; an empty profile is the runner's default. A probe still running at
// the deadline reads unknown and is cancelled; Shutdown waits for it.
func (p *Profiles) Status(ctx context.Context) ([]*qroutonv1.ProfileStatus, error) {
	if err := environmentReady(environ.Settle(ctx)); err != nil {
		return nil, err
	}
	runners, err := p.profiled()
	if err != nil {
		return nil, err
	}
	cfg := p.cfg.Snapshot()
	var probes []*qroutonv1.ProfileStatus
	var profiles []config.RunnerProfile
	for _, r := range runners {
		probes = append(probes, &qroutonv1.ProfileStatus{Runner: r.ID, State: string(launch.SignInUnknown)})
		profiles = append(profiles, config.RunnerProfile{})
		for _, profile := range cfg.Profiles[r.ID] {
			probes = append(probes, &qroutonv1.ProfileStatus{Runner: r.ID, Profile: profile.ID, State: string(launch.SignInUnknown)})
			profiles = append(profiles, profile)
		}
	}
	ctx, cancel := withinCore(p.ctx, ctx)
	defer cancel()
	ctx, stop := context.WithTimeout(ctx, p.probeTimeout)
	defer stop()
	type probed struct {
		at     int
		signIn launch.SignIn
	}
	results := make(chan probed, len(probes))
	for i, probe := range probes {
		runner, profile := probe.GetRunner(), profiles[i]
		if err := p.probing.Go(func() { results <- probed{i, p.launcher.ProbeSignIn(ctx, runner, profile)} }); err != nil {
			return nil, err
		}
	}
	for range probes {
		select {
		case r := <-results:
			probes[r.at].State, probes[r.at].Email = string(r.signIn.State), r.signIn.Email
		case <-ctx.Done():
			return probes, nil
		}
	}
	return probes, nil
}

// stop waits for every probe, once the core's context has cancelled them.
func (p *Profiles) stop() { p.probing.close(nil) }

// SignIn opens the runner's login in a tab of the session on screen and
// answers the tab's id, whose exit says the login has finished.
func (p *Profiles) SignIn(runner, id string) (string, error) {
	return p.signIn(p.sessions.Current().Slug(), runner, id, true)
}

// SignInFor leaves the choice of tab to the view that asked to sign in.
func (p *Profiles) SignInFor(slug, runner, id string) (string, error) {
	return p.signIn(slug, runner, id, false)
}

func (p *Profiles) signIn(slug, runner, id string, selectTab bool) (string, error) {
	owner := p.sessions.BySlug(slug)
	if owner == nil || owner.Root() == "" {
		return "", ErrNoSessionShown
	}
	profile := config.RunnerProfile{}
	label := fmt.Sprintf(signInLabelFormat, launch.RunnerLabel(runner))
	if id != "" {
		var ok bool
		if profile, ok = p.cfg.Profile(runner, id); !ok {
			return "", missingProfile(runner, id)
		}
		if err := launch.PrepareProfileDir(profile.Dir); err != nil {
			return "", err
		}
		label = fmt.Sprintf(signInProfileLabelFormat, launch.RunnerLabel(runner), profile.Label)
	}
	if p.launcher == nil {
		return "", fmt.Errorf("%w: %q", launch.ErrRunnerUnavailable, runner)
	}
	argv, err := p.launcher.SignInCommand(runner, profile)
	if err != nil {
		return "", err
	}
	return p.windows.openAgentWindow(owner, workbench.WindowOptions{
		Kind:    workbench.KindTerminal,
		Label:   label,
		Icon:    workbench.IconCommand,
		Cwd:     owner.Root(),
		Command: argv,
		Select:  selectTab,
	})
}
