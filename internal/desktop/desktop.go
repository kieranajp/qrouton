// Package desktop is qrouton's workbench: one Wails conversation window, the
// services its page binds, and the local client the core reaches the machine
// through.
package desktop

import (
	"context"
	"io/fs"
	"net/http"
	"path/filepath"
	"sync"
	"sync/atomic"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/vault"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/wailsapp/wails/v3/pkg/application"
)

type Options struct {
	Icon []byte
	// Version is the packaged release the binary was built as. Empty in a dev
	// build, which turns the update check off.
	Version string
	// SessionRoot is empty when there is no session to open on, which is the
	// window whose only content is the assembly overlay.
	SessionRoot string
	// Resume asks the runner of the session the workbench opens on to continue
	// its previous conversation. A session the rail boots always resumes.
	Resume bool
	// Root is where sessions live, so the rail can boot one this workbench has
	// never run.
	Root string
	// Socket answers the launcher's readiness poll.
	Socket string
	// Inspect leaves the webview its own right-click menu, for Inspect Element,
	// and logs the page's WebGL renderers coming and going.
	Inspect bool
	// Scoped starts every session and tab in a systemd user scope of its own.
	Scoped bool
	// Ticket is a canonical ticket offered after session boot is wired and
	// before the page can claim a blank draft. TicketPrompt is the full prompt
	// the external tool generated for the eventual runner's first turn.
	Ticket       string
	TicketPrompt string
	// LinearCommand is the executable and fixed arguments written before
	// Linear's issue identifier template in coding-tools.json.
	LinearCommand     []string
	LinearEnvironment []string
	Env               []string
	Config            *config.Config

	// Launcher builds every command the workbench runs; Validator and Relauncher
	// answer the settings panel and first run.
	Launcher   Launcher
	Validator  Validator
	Relauncher Relauncher

	updates *Updates
	// checkPlacement looks for misplaced thoughts folders once the core serves.
	checkPlacement bool
	// bind registers the adapters that call the core through the in-process server.
	bind func(*inProcess)
	// served is the in-process server once run has started it.
	served *atomic.Pointer[inProcess]
	// asked is the quit the core asks for, which the asking call's adapter runs.
	asked *askedQuit
	// serve builds the core and serves it; local answers the calls it makes on this machine.
	serve server
	local *localClient
	// serveBrowser opens the session start endpoint; nil is the in-process server's own.
	serveBrowser func(cfg *config.Config, port int) error
}

// Run opens the workbench and blocks until the window closes. Every session it
// booted goes with it; nothing survives in the background.
func Run(opts Options) error {
	// A workbench with no way to build an agent command is an error; a workbench
	// with no session is the ordinary case.
	if opts.Launcher == nil {
		return core.ErrNoAgentCommand
	}
	if opts.Socket == "" {
		return ErrNoControlSocket
	}
	if opts.Config == nil {
		return core.ErrNoConfig
	}
	assets, err := frontend()
	if err != nil {
		return err
	}
	// The asset routes are built into the renderer, which is built before the
	// server they read through: they hold the variable rather than the server.
	var served atomic.Pointer[inProcess]
	opts.served = &served
	decks, galleries := coreAssets(served.Load)
	r := newWailsRenderer(assets, opts.Icon, opts.Config.EffectiveUIScale, decks, galleries)
	client := newLocalClient(r, opts.Launcher, r.chooseDirectory)
	opts.local = client
	opts.asked = &askedQuit{}
	options := coreOptions(opts, opts.asked.ask)
	options.Vault, options.Ollama = core.OpenVault(opts.Config), vault.NewOllama()
	opts.serve = func(socket, build string) (*api.InProcess, error) { return api.Start(options, socket, build) }
	quit := quitter(stack(&served), r)
	opts.asked.quit = quit
	updates := newUpdates(opts.Version, r.Emit, http.DefaultClient, updateEndpoint)
	opts.updates = updates
	r.register(application.NewService(updates))
	opts.bind = func(in *inProcess) {
		r.register(application.NewService(&Ollama{ollama: in.ollama}))
		r.register(application.NewService(&Term{terminals: in.terminals}))
		r.register(application.NewService(&Windows{windows: in.windows, terminals: in.terminals, chrome: in.chrome}))
		r.register(application.NewService(&Sessions{sessions: in.sessions}))
		r.register(application.NewService(&BugReports{reports: in.bugReports}))
		r.register(application.NewService(in.chrome))
		r.register(application.NewService(&Dashboard{dashboard: in.dashboard}))
		r.register(application.NewService(newWebGLLog(webglLogPath(opts.Inspect), in.terminalSession)))
		r.register(application.NewService(&Repositories{repos: in.repos}))
		r.register(application.NewService(&Orgs{repos: in.repos}))
		r.register(application.NewService(&Assembly{assembly: in.assembly}))
		r.register(application.NewService(&Picker{picker: in.picker}))
		r.register(application.NewService(&Settings{settings: in.settings, quit: opts.asked}))
		r.register(application.NewService(&Profiles{profiles: in.profiles, chrome: in.chrome, choose: client.ChooseDirectory}))
		r.register(application.NewService(&FirstRun{firstRun: in.firstRun, choose: client.ChooseDirectory, quit: opts.asked}))
		r.register(application.NewService(&Placement{placement: in.placement}))
	}
	r.register(application.NewService(newPresenter(r, r.Emit)))
	opts.checkPlacement = true
	return run(r, opts, quit)
}

// quitter is the teardown the main window's OnClose runs, shared with the core's
// own quit. stop must come before the toolkit's quit, which on macOS exits the
// process.
func quitter(stop func(), r renderer) func() {
	return sync.OnceFunc(func() {
		stop()
		r.Quit()
	})
}

// stack takes the server and its core down once one is serving; before then
// there is no core to stop.
func stack(served *atomic.Pointer[inProcess]) func() {
	return func() {
		if in := served.Load(); in != nil {
			in.Close()
		}
	}
}

// askedQuit is a quit the core asks for from inside a call. Close waits for
// that call and closes its connection, so the call's adapter quits once the
// reply is in.
type askedQuit struct {
	asked atomic.Bool
	quit  func()
}

func (a *askedQuit) ask() { a.asked.Store(true) }

// honour runs the quit when the core asked for one.
func (a *askedQuit) honour() {
	if a != nil && a.asked.Load() {
		a.quit()
	}
}

// coreOptions is the core's share of opts. quit is the workbench's teardown.
func coreOptions(opts Options, quit func()) core.Options {
	validateEditor, validateLaunch := validators(opts.Validator)
	return core.Options{
		Root:              opts.Root,
		Config:            opts.Config,
		Launcher:          opts.Launcher,
		ValidateEditor:    validateEditor,
		ValidateLaunch:    validateLaunch,
		Relaunch:          relaunchWith(opts.Relauncher),
		Quit:              quit,
		LinearCommand:     opts.LinearCommand,
		LinearEnvironment: opts.LinearEnvironment,
		Scoped:            opts.Scoped,
	}
}

func validators(v Validator) (func([]string) error, func(map[string][]string) error) {
	if v == nil {
		return nil, nil
	}
	return v.ValidateEditor, v.ValidateLaunch
}

func relaunchWith(r Relauncher) func(func() (string, string)) error {
	if r == nil {
		return nil
	}
	return r.Relaunch
}

// run is Run with the renderer and the server already chosen, so the window
// lifecycle and the control socket are exercised against a double instead of a
// display.
func run(r renderer, opts Options, quit func()) error {
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	if opts.updates != nil {
		go opts.updates.watch(ctx, updateInterval)
	}
	local := opts.local
	if local == nil {
		local = newLocalClient(r, opts.Launcher, nil)
	}
	in, err := startInProcess(opts.serve, opts.Socket, opts.Version, r.Emit, local)
	if err != nil {
		return err
	}
	defer in.Close()
	if opts.served != nil {
		opts.served.Store(in)
	}
	if opts.bind != nil {
		opts.bind(in)
	}
	if opts.checkPlacement {
		if _, err := in.workbench.CheckPlacement(ctx, &qroutonv1.WorkbenchServiceCheckPlacementRequest{}); err != nil {
			return api.FromStatus(err)
		}
	}
	in.serveBrowser(opts.Config, opts.serveBrowser)
	if opts.Ticket != "" {
		if _, err := in.workbench.Offer(ctx, &qroutonv1.WorkbenchServiceOfferRequest{Url: opts.Ticket, Prompt: opts.TicketPrompt}); err != nil {
			return api.FromStatus(err)
		}
	}
	if err := workbench.Publish(opts.Socket); err != nil {
		return err
	}
	defer workbench.Unpublish(opts.Socket)
	titleRoot := opts.SessionRoot
	current, err := in.workbench.CurrentSession(ctx, &qroutonv1.WorkbenchServiceCurrentSessionRequest{})
	if err != nil {
		return api.FromStatus(err)
	}
	if shown := string(current.GetRoot()); shown != "" {
		titleRoot = shown
	}

	// Closing the conversation window ends the app.
	if err := r.Open(windowSpec{
		Name:    mainWindowName,
		Title:   windowTitle(titleRoot),
		URL:     pageURL(opts.Inspect),
		Width:   mainWindowWidth,
		Height:  mainWindowHeight,
		Focus:   true,
		OnClose: quit,
	}); err != nil {
		return err
	}
	if opts.Ticket == "" && opts.SessionRoot != "" {
		if _, err := in.workbench.OpenSession(ctx, &qroutonv1.WorkbenchServiceOpenSessionRequest{Root: []byte(opts.SessionRoot), Resume: opts.Resume}); err != nil {
			return api.FromStatus(err)
		}
	}
	return r.Run()
}

func windowTitle(root string) string {
	if root == "" {
		return mainWindowTitle
	}
	return mainWindowTitle + titleSeparator + filepath.Base(root)
}

func frontend() (fs.FS, error) {
	assets, err := fs.Sub(assetFS, assetRoot)
	if err != nil {
		return nil, err
	}
	if err := validateFrontend(assets); err != nil {
		return nil, err
	}
	return assets, nil
}

func pageURL(inspect bool) string {
	if inspect {
		return frontendRoot + "?" + inspectQuery
	}
	return frontendRoot
}
