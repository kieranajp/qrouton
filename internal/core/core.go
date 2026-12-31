package core

import (
	"context"
	"fmt"
	"io"
	"net/http"
	"slices"
	"sync"
	"time"

	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/vault"
	"github.com/kieranajp/qrouton/internal/workbench"
)

type Options struct {
	// Version is the release this process was built as. Empty never checks for another.
	Version string
	// Root is where sessions live, so the rail can boot one this workbench has
	// never run.
	Root     string
	Config   *config.Config
	Launcher Launcher
	// Vault is the thoughts index the control socket searches; nil serves none.
	Vault *vault.Set
	// Ollama is the embedding server Settings reports on; nil leaves Core.Ollama unset.
	Ollama OllamaClient

	// ValidateEditor and ValidateLaunch answer the settings panel; nil accepts.
	ValidateEditor func([]string) error
	ValidateLaunch func(map[string][]string) error
	// Relaunch replaces the workbench with one reading config.json afresh, carrying
	// the ticket pending supplies. Nil leaves settings and first run unable to.
	Relaunch func(pending func() (url, prompt string)) error
	// ReplaceHost transfers host-only settings and a pending offer to a fresh daemon.
	ReplaceHost func(pending func() (url, prompt string)) error
	// Launched answers another launch of qrouton that found this process. The
	// func it returns runs once the launcher has its answer.
	Launched func(workbench.LaunchRequest) (workbench.LaunchAnswer, func())
	// Stopped answers a request to stop this process, in the same way.
	Stopped func(workbench.StopRequest) (workbench.StopAnswer, func())
	// Restarted answers a request to give way to the installed build, in the same way.
	Restarted func(workbench.RestartRequest) (workbench.RestartAnswer, func())
	// Status describes this process and changes nothing.
	Status func() workbench.StatusAnswer
	// Quit asks for the workbench to go once a relaunch has a successor. The core
	// calls it from inside a call, so it must not wait for that call to return.
	Quit func()
	// LinearCommand and LinearEnvironment are what Settings installs for Linear.
	LinearCommand     []string
	LinearEnvironment []string
	// GitHubCredential answers the dashboard's GitHub token; nil asks gh, then the environment.
	GitHubCredential func(ctx context.Context) (github.Credential, string)
	// GitHubClient is what the dashboard and the release check ask GitHub
	// through; nil is http.DefaultClient.
	GitHubClient *http.Client
	// Scoped starts every session and tab in a systemd user scope of its own.
	Scoped bool
	// Rehearsal serves without the watchers, which run git and ask GitHub.
	Rehearsal bool
	// CreateSession assembles a started session on disk; nil is session.Create.
	CreateSession func(context.Context, *config.Config, session.CreateRequest, session.ProgressFunc) (string, error)
}

type Core struct {
	Sessions   *Sessions
	Term       *Term
	Windows    *Windows
	BugReports *BugReports
	Chrome     *Chrome
	Dashboard  *Dashboard
	Updates    *Updates
	Ollama     *Ollama
	Vault      *vault.Set

	Assembly     *Assembly
	Repositories *Repositories
	Orgs         *Orgs
	Picker       *Picker

	Settings  *Settings
	Profiles  *Profiles
	FirstRun  *FirstRun
	Placement *Placement

	opts   Options
	client WorkbenchClient
	ctx    context.Context
	cancel context.CancelFunc
	server io.Closer
	once   sync.Once
	// searches are the socket's vault searches, which write the vault's cache.
	searches tracker
}

func New(opts Options, client WorkbenchClient, events Events) *Core {
	ctx, cancel := context.WithCancel(context.Background())
	reg := newSessions()
	windows := newWindows(events, reg)
	reg.scoped, windows.terminals.scoped = opts.Scoped, opts.Scoped
	c := &Core{
		Sessions:   reg,
		Term:       newTerm(reg, events),
		Windows:    windows,
		BugReports: newBugReports(reg),
		Chrome:     newChrome(events),
		Vault:      opts.Vault,
		opts:       opts,
		client:     client,
		ctx:        ctx,
		cancel:     cancel,
	}
	if opts.Ollama != nil {
		c.Ollama = NewOllama(opts.Ollama, events)
	}
	var signal func(string)
	var runners func() ([]assembly.Runner, error)
	if opts.Launcher != nil {
		signal, runners = opts.Launcher.Signal, opts.Launcher.Runners
	}
	c.Repositories = newRepositories(ctx, opts.Config, events)
	githubClient := opts.GitHubClient
	if githubClient == nil {
		githubClient = http.DefaultClient
	}
	dashboardAPI := liveDashboardAPI(githubClient)
	if opts.GitHubCredential != nil {
		dashboardAPI.credential = opts.GitHubCredential
	}
	c.Dashboard = newDashboard(opts.Root, func() bool { return reg.Current() != nil }, events,
		dashboardAPI, time.Now, config.PullsCachePath())
	c.Dashboard.attached = func() bool { return client.Supports(CapabilityWindow) }
	c.Updates = newUpdates(opts.Version, githubClient, func() bool { return client.Supports(CapabilityUpdates) }, events)
	reg.views, _ = client.(sessionViews)
	c.Chrome.bindSessions(reg, opts.Root, opts.Config, c.Dashboard)
	c.Orgs = &Orgs{cfg: opts.Config}
	c.Assembly = newAssembly(ctx, opts.Config, c.Repositories, reg, events, signal, runners)
	if opts.CreateSession != nil {
		c.Assembly.create = opts.CreateSession
	}
	c.Assembly.started = startedSources{root: opts.Root, pulls: c.Dashboard}
	c.Assembly.boot = func(root, runnerID, profileID string) error {
		return reg.startHidden(root, runnerID, profileID, c.Term.startHidden)
	}
	c.Picker = newPicker(ctx, opts.Config, reg, c.Repositories, events, signal)
	c.Settings = newSettings(opts.Config, events, opts.ValidateEditor, opts.ValidateLaunch, opts.LinearCommand,
		opts.LinearEnvironment, withoutTicket(opts.Relaunch), opts.Quit, reg.Touch, ReconfigureVault(c.Vault), runners)
	c.Profiles = newProfiles(ctx, opts.Config, ReconfigureVault(c.Vault), runners, opts.Launcher, reg, windows, client)
	c.FirstRun = newFirstRun(opts.Config, reg.Touch, pendingRelaunch(opts.Relaunch, c.PendingTicket), opts.Quit,
		ReconfigureVault(c.Vault))
	if opts.ReplaceHost != nil {
		c.Settings.applyHost = c.replaceHost
		c.FirstRun.applyHost = c.replaceHost
	}
	c.Placement = newPlacement(opts.Config, reg)
	c.FirstRun.onWelcomed = c.Placement.CheckInBackground
	c.wire(events)
	return c
}

// vaultSearch lends a socket search the core's context, bounded under the
// socket's deadline, and counts it so Shutdown waits for it.
func (c *Core) vaultSearch() (context.Context, func(), error) {
	done, err := c.searches.track()
	if err != nil {
		return nil, nil, err
	}
	ctx, cancel := context.WithTimeout(c.ctx, vaultTimeout)
	return ctx, func() {
		cancel()
		done()
	}, nil
}

// tracker counts work Shutdown waits for, and refuses more once closed.
type tracker struct {
	mu       sync.Mutex
	closed   bool
	running  sync.WaitGroup
	tracked  int
	retiring bool
}

// Go runs f counted, unless the tracker has closed.
func (t *tracker) Go(f func()) error {
	done, err := t.track()
	if err != nil {
		return err
	}
	go func() { defer done(); f() }()
	return nil
}

func (t *tracker) track() (func(), error) {
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.closed || t.retiring {
		return nil, ErrShuttingDown
	}
	t.running.Add(1)
	t.tracked++
	return func() {
		t.mu.Lock()
		t.tracked--
		t.mu.Unlock()
		t.running.Done()
	}, nil
}

func (t *tracker) busy() bool {
	t.mu.Lock()
	defer t.mu.Unlock()
	return t.tracked != 0
}

// close refuses new work, runs cancel when there is one, and waits for what runs.
func (t *tracker) close(cancel func()) {
	t.mu.Lock()
	t.closed = true
	t.mu.Unlock()
	if cancel != nil {
		cancel()
	}
	t.running.Wait()
}

// withinCore derives a context from the core's that also ends with the caller's,
// so neither a quit nor a caller that leaves waits out a call to the network.
func withinCore(core, caller context.Context) (context.Context, context.CancelFunc) {
	ctx, cancel := context.WithCancel(core)
	stop := context.AfterFunc(caller, cancel)
	return ctx, func() {
		stop()
		cancel()
	}
}

func (c *Core) wire(events Events) {
	reg, windows, opts, client := c.Sessions, c.Windows, c.opts, c.client
	launcher := opts.Launcher
	shell := &shellWindow{windows: windows, launcher: launcher}
	overviewTab := &overviewWindow{windows: windows}

	reg.boot = booting{
		root: func(slug string) string { return session.Resumable(opts.Root, slug) },
		stickers: func() []session.Sticker {
			var ids []session.Sticker
			for _, s := range opts.Config.EffectiveStickers() {
				ids = append(ids, session.Sticker(s.ID))
			}
			return ids
		},
		agent: agentCommand(launcher),
		serve: func(state *SessionState, socket string) (io.Closer, error) {
			ring := ringer(opts.Config, client, state, func(s *SessionState) bool {
				if reg.views != nil {
					return reg.views.FocusedOn(c.ctx, s.Slug(), reg.Current() == s)
				}
				return reg.Current() == s && client.Focused()
			})
			notify := attend(state, func() *SessionState {
				if slices.Contains(reg.watched(), state) {
					return state
				}
				return nil
			}, reg.Touch, ring)
			return serveControl(socket, windows, state, controlHooks{
				bugReports: c.BugReports,
				vault:      c.Vault,
				thoughts:   opts.Config.ThoughtsRoots,
				search:     c.vaultSearch,
				attention: func(value string, generation uint64) {
					notify(state.agents.attention(generation, value))
				},
				ring: ring,
				generation: func(req workbench.RunnerGenerationRequest) {
					if req.Provider != state.provider {
						return
					}
					if state.agents.begin(req.Provider, req.Generation) {
						reg.Touch()
					}
				},
				lifecycle: func(req workbench.DelegatedLifecycleRequest) {
					if state.agents.lifecycle(req) {
						reg.Touch()
					}
				},
				agentEvent: func(req workbench.AgentEventRequest) {
					// Before apply, which drops helper and stale events: the pull request exists either way.
					if req.PullRequestCreated {
						reg.pullRequestsChanged(state.Root())
					}
					state.keepConversation(req)
					notify(state.agents.apply(req))
				},
				picker: reg.QueuePicker,
			})
		},
		shown: func(state *SessionState) {
			client.SessionShown(state.Root())
		},
		presented: func(state *SessionState) {
			if root := state.Root(); root != "" {
				_ = session.MarkOpened(root, time.Now())
			}
			overviewTab.open(state)
		},
		teardown: windows.stop,
		// The destructive paths address a session by the sessions root and the
		// manifest's slug, so opts.Root is what they take and not the session's own.
		uncommitted: func(root string) ([]string, error) { return session.Uncommitted(opts.Root, root) },
		cleanup:     func(root string) error { return session.Remove(opts.Root, root) },
		profile: func(runnerID, profileID string) (config.RunnerProfile, bool) {
			if opts.Config == nil {
				return config.RunnerProfile{}, false
			}
			return opts.Config.Profile(runnerID, profileID)
		},
		environ: environ.Environ,
	}
	tree := func(state *SessionState) status.AgentTree { return sessionTree(opts.Config, state) }
	reg.trees = newAgentTrees(events, agentTreeInterval, reg.watched, tree)
	c.Chrome.answerTrees(func(slug string) status.AgentTree {
		if state := reg.BySlug(slug); state != nil {
			return tree(state)
		}
		return coldTree(opts.Config, session.Resumable(opts.Root, slug))
	})

	// A supervisor exiting ends only its own session, and a failed one keeps its
	// terminal readable.
	c.Term.whenChildExits(func(state *SessionState, code int) {
		if state.agents.exitWithProvider(state.provider, code) {
			reg.Touch()
		}
		if code == 0 {
			reg.retire(state)
		}
	})

	windows.newShell = shell.another
	windows.newDocument = func(owner *SessionState, name string, line int) (workbench.WindowOptions, error) {
		if owner == nil || launcher == nil {
			return workbench.WindowOptions{}, ErrNoEditorCommand
		}
		return launcher.Document(owner.Root(), name, line)
	}
}

// Start serves the process socket and starts the watchers that run for the
// core's lifetime.
func (c *Core) Start(socket string) error {
	server, err := serveControl(socket, c.Windows, nil, controlHooks{
		picker:     c.Sessions.QueuePicker,
		openTicket: c.Offer,
		focus:      c.client.Raise,
		launch:     c.opts.Launched,
		stop:       c.opts.Stopped,
		restart:    c.opts.Restarted,
		status:     c.opts.Status,
	})
	if err != nil {
		return err
	}
	c.server = server
	if c.opts.Rehearsal {
		return nil
	}
	c.Dashboard.start(c.ctx)
	c.Updates.start(c.ctx)
	go c.Chrome.watch(c.ctx)
	if c.Vault != nil {
		c.Vault.Warm(c.ctx)
	}
	if c.Ollama != nil {
		c.Ollama.Bind(c.ctx)
	}
	return nil
}

// Offer routes a ticket opened from outside the window, over the process
// socket or at launch.
func (c *Core) Offer(url, prompt string) (string, error) { return c.Assembly.offer(url, prompt) }

// PendingTicket is the unclaimed ticket and prompt a relaunch carries.
func (c *Core) PendingTicket() (string, string) { return c.Assembly.pendingTicket() }

// OpenSession boots the session at root and puts it on screen.
func (c *Core) OpenSession(root string, resume bool) error {
	return c.OpenSessionFor(root, resume, nil)
}

func (c *Core) OpenSessionFor(root string, resume bool, view SessionView) error {
	return c.Sessions.adopt(root, "", "", resume, view)
}

// CancelStarts refuses new session starts and creates, cancels the running
// ones and waits for each to return. Calling it again does nothing more.
func (c *Core) CancelStarts() { c.Assembly.closeStarts() }

// Shutdown ends the session starts, then stops every tab while its session is
// still there, then every session, then the process socket and the watchers.
// Only the first call does anything.
func (c *Core) Shutdown() {
	c.once.Do(func() {
		c.CancelStarts()
		c.Windows.stopAll()
		c.Sessions.stopAll()
		if c.server != nil {
			_ = c.server.Close()
		}
		c.searches.close(c.cancel)
		c.Profiles.stop()
		c.Picker.stop()
		c.Repositories.stop()
		c.Dashboard.stop()
		c.Updates.wait()
		c.Placement.wait()
		if c.Vault != nil {
			c.Vault.Wait()
		}
	})
}

// TerminalSession identifies the session and its conversation for a terminal
// or a document whose fixed line goes to that conversation.
func (c *Core) TerminalSession(id string) (slug, conversation string) {
	if state, ok := c.Sessions.ByTerminal(id); ok {
		return state.Slug(), id
	}
	if window, ok := c.Windows.window(id); ok && window.session != nil {
		return window.session.Slug(), window.session.terminal
	}
	return "", ""
}

// ringer is the one place a session's chime is rung from, so the setting, the
// session in front of the user, and the once-until-you-type rule cannot be
// skipped by any caller.
func ringer(cfg *config.Config, client WorkbenchClient, state *SessionState, watched func(*SessionState) bool) func() {
	return func() {
		if (cfg != nil && cfg.Snapshot().Quiet) || watched(state) || !state.agents.ring() {
			return
		}
		client.Chime(state.Root())
	}
}

// attend is the one path a session's attention change takes: mark it seen if
// it is on screen, push the chrome, and ring when the change asks for it.
func attend(state *SessionState, shown func() *SessionState, touch, ring func()) func(changed, alert bool) {
	return func(changed, alert bool) {
		if !changed {
			return
		}
		if shown() == state {
			state.agents.seen()
		}
		touch()
		if alert {
			ring()
		}
	}
}

// sessionTree names the profile the session booted on rather than the manifest's.
func sessionTree(cfg *config.Config, state *SessionState) status.AgentTree {
	snapshot := state.agents.snapshot()
	fallback := ""
	if snapshot.Provider == "" {
		fallback, _ = manifestAgent(state.Root())
	}
	tree := agentTree(snapshot, fallback, state.Root())
	tree.ProfileLabel = profileLabel(cfg, tree.Provider, state.profile)
	return tree
}

func coldTree(cfg *config.Config, root string) status.AgentTree {
	runner, profile := manifestAgent(root)
	tree := agentTree(agentActivitySnapshot{}, runner, "")
	tree.ProfileLabel = profileLabel(cfg, runner, profile)
	return tree
}

func manifestAgent(root string) (runner, profile string) {
	if root == "" {
		return "", ""
	}
	m, err := session.Load(root)
	if err != nil {
		return "", ""
	}
	return m.Runner, m.Profile
}

// overviewWindow opens the session's Overview tab. Adoption may call it again once
// the session is known, which must not leave two.
type overviewWindow struct {
	windows *Windows
}

func (a *overviewWindow) open(owner *SessionState) {
	if owner == nil {
		return
	}
	owner.mu.Lock()
	defer owner.mu.Unlock()
	if owner.overviewWindow != "" && a.windows.exists(owner.overviewWindow) {
		return
	}
	id, err := a.windows.openStructural(owner, workbench.WindowOptions{
		Kind: workbench.KindOverview, Label: overviewWindowLabel, Icon: workbench.IconTree,
	})
	if err != nil {
		return
	}
	owner.overviewWindow = id
}

// shellWindow opens the user shells the session asks for. The numbering is the
// session's, so a second one restarts it.
type shellWindow struct {
	windows  *Windows
	launcher Launcher
}

// another is the tab strip's + button.
func (s *shellWindow) another(owner *SessionState) (string, error) {
	if owner == nil {
		return "", ErrNoShellCommand
	}
	owner.mu.Lock()
	defer owner.mu.Unlock()
	return s.spawn(owner)
}

// spawn is called with the session's lock held, so the numbering matches the
// order the tabs open in.
func (s *shellWindow) spawn(owner *SessionState) (string, error) {
	root := owner.Root()
	if root == "" || s.launcher == nil {
		return "", ErrNoShellCommand
	}
	argv := s.launcher.Shell(root)
	if len(argv) == 0 {
		return "", ErrNoShellCommand
	}
	owner.shells++
	return s.windows.openShell(owner, workbench.WindowOptions{
		Kind:        workbench.KindTerminal,
		Label:       shellLabel(owner.shells),
		Icon:        workbench.IconShell,
		Cwd:         root,
		Command:     argv,
		CloseOnExit: true,
	})
}

func shellLabel(n int) string {
	if n <= 1 {
		return shellWindowLabel
	}
	return fmt.Sprintf(shellWindowLabelNumbers, n)
}

func agentCommand(launcher Launcher) func(AgentRequest) (AgentCommand, error) {
	if launcher == nil {
		return nil
	}
	return launcher.Agent
}

func pendingRelaunch(relaunch func(func() (string, string)) error, pending func() (string, string)) func() error {
	if relaunch == nil {
		return nil
	}
	return func() error { return relaunch(pending) }
}

// withoutTicket relaunches carrying no pending ticket, as a settings restart has none.
func withoutTicket(relaunch func(func() (string, string)) error) func() error {
	if relaunch == nil {
		return nil
	}
	return func() error { return relaunch(nil) }
}

// replaceHost hands the daemon over for settings only a fresh one can apply.
func (c *Core) replaceHost() error { return c.Replace(KeepWork, c.opts.ReplaceHost) }

// Work is what a replacement does about the agents and tabs that are running.
type Work int

const (
	// KeepWork refuses to replace a daemon that has any.
	KeepWork Work = iota
	// StopWork is for a user who chose to end them. They end only once this core
	// shuts down, which must wait until the successor has published.
	StopWork
)

// Replace is HandOver for a daemon that has a successor. That one could not show
// a ticket's session that this one has promised to, once it has an environment.
func (c *Core) Replace(work Work, start func(pending func() (string, string)) error) error {
	if c.Assembly.showing.busy() {
		return ErrHostBusy
	}
	return c.handOver(work, start)
}

// HandOver runs start, which brings up a successor, only while nothing here
// would be lost: no live agent, no tab process and no start in flight. It
// closes admission before looking, so a concurrent start either keeps this
// daemon alive or meets a closed gate. The gate reopens if start fails.
func (c *Core) HandOver(start func(pending func() (string, string)) error) error {
	return c.handOver(KeepWork, start)
}

func (c *Core) handOver(work Work, start func(pending func() (string, string)) error) error {
	s, starts := c.Sessions, &c.Assembly.starts
	if !s.showMu.TryLock() {
		return ErrHostBusy
	}
	starts.mu.Lock()
	if starts.closed || starts.retiring || starts.tracked != 0 {
		starts.mu.Unlock()
		s.showMu.Unlock()
		return ErrHostBusy
	}
	s.retiring.Store(true)
	starts.retiring = true
	starts.mu.Unlock()
	busy := work == KeepWork && c.working()
	s.showMu.Unlock()

	err := ErrHostBusy
	if !busy {
		// A ticket can hold the launch lock while waiting for Show.
		err = start(c.PendingTicket)
	}
	if err != nil {
		starts.mu.Lock()
		s.retiring.Store(false)
		starts.retiring = false
		starts.mu.Unlock()
	}
	return err
}

// Working reports whether an agent, a tab process or a session start is running.
func (c *Core) Working() bool {
	return c.Assembly.starts.busy() || c.working()
}

func (c *Core) working() bool {
	for _, state := range c.Sessions.all() {
		if state.alive() {
			return true
		}
	}
	busy := false
	c.Windows.each(func(_ string, window *agentWindow) {
		if terminal, ok := window.terminal(); ok && terminal.process != nil && !terminal.process.Done() {
			busy = true
		}
	})
	return busy
}
