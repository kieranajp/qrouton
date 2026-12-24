// Package desktop is qrouton's workbench: one Wails conversation window, the
// services its page binds, and the local client the core reaches the machine
// through.
package desktop

import (
	"context"
	"io/fs"
	"net/http"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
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
	// Socket names the daemon control socket. Ready acknowledges this window.
	Socket string
	Ready  func() error
	// Host is the machine to reach over ssh, or empty for this one.
	Host string
	// Asker is where the first connection to Host sends ssh's questions.
	Asker string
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
	// Opener opens the window that replaces this one on another machine.
	Opener Opener
	// Reviver finds the next daemon when this window's goes; nil leaves it waiting.
	Reviver Reviver
	// Notices are shown once the window is up.
	Notices []string

	updates *Updates
	// checkPlacement looks for misplaced thoughts folders once the core serves.
	checkPlacement bool
	// bind registers the adapters once the daemon answers.
	bind func(*workbenchClient)
	// served is the desktop connection after Hello.
	served *atomic.Pointer[workbenchClient]
	// asked is the quit the core asks for, which the asking call's adapter runs.
	asked   *askedQuit
	connect func(string, string, emitter, core.Client) (*workbenchClient, error)
	local   *localClient
	// remote is the link to Host, which the page may retry.
	remote *remoteLink
}

// Run attaches a desktop until its window closes. Sessions live in the daemon.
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
	// Asset routes are installed before the client connects.
	var served atomic.Pointer[workbenchClient]
	opts.served = &served
	decks, galleries := coreAssets(served.Load)
	r := newWailsRenderer(assets, opts.Icon, opts.Config.EffectiveUIScale, decks, galleries)
	choose := r.chooseDirectory
	if opts.Host != "" {
		choose = nil
	}
	client := newLocalClient(r, opts.Launcher, choose)
	client.host = opts.Host
	opts.local = client
	opts.asked = &askedQuit{relaunch: opts.Relauncher}
	quit := quitter(stack(&served), r)
	opts.asked.quit = quit
	updates := newUpdates(opts.Version, r.Emit, http.DefaultClient, updateEndpoint)
	opts.updates = updates
	r.register(application.NewService(updates))
	machine := &Machine{host: opts.Host, opener: opts.Opener, emit: r.Emit, quit: quit}
	if opts.Host != "" {
		opts.remote = newRemoteLink(opts.Host, hooksInto(r, opts.Host), machine.announce)
		opts.remote.asker, opts.remote.ask = opts.Asker, machine.ask
		machine.link = opts.remote
	}
	r.register(application.NewService(machine))
	opts.bind = func(in *workbenchClient) {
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

// On macOS Quit can exit without running defers.
func stack(served *atomic.Pointer[workbenchClient]) func() {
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
	asked    atomic.Bool
	relaunch Relauncher
	quit     func()
}

func (a *askedQuit) ask() { a.asked.Store(true) }

// honour waits for the replacement window before closing this one.
func (a *askedQuit) honour() error {
	if a == nil {
		return nil
	}
	if a.relaunch != nil {
		if err := a.relaunch.Relaunch(nil); err != nil {
			return err
		}
		a.ask()
	}
	if a.asked.Load() {
		a.quit()
	}
	return nil
}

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
	connect := opts.connect
	if connect == nil {
		connect = func(socket, version string, emit emitter, local core.Client) (*workbenchClient, error) {
			if opts.remote != nil {
				return dialHost(opts.remote, version, emit, local)
			}
			page := hooksInto(r, "")
			return dialDaemon(newDaemonLink(socket, opts.Reviver, page.alert, page.reborn), version, emit, local)
		}
	}
	in, err := connect(opts.Socket, opts.Version, r.Emit, local)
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
	if opts.Ticket != "" {
		if _, err := in.workbench.Offer(ctx, &qroutonv1.WorkbenchServiceOfferRequest{Url: opts.Ticket, Prompt: opts.TicketPrompt}); err != nil {
			return api.FromStatus(err)
		}
	}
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
		Title:   windowTitle(opts.Host, titleRoot),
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
	if len(opts.Notices) > 0 {
		r.Alert(alertTitle, strings.Join(opts.Notices, "\n\n"))
	}
	if opts.Ready != nil {
		if err := opts.Ready(); err != nil {
			return err
		}
	}
	return r.Run()
}

func hooksInto(r renderer, host string) pageHooks {
	return pageHooks{alert: func(text string) { r.Alert(alertTitle, text) }, reborn: func() {
		r.Retitle(mainWindowName, windowTitle(host, ""))
		r.Reload(mainWindowName)
	}}
}

func windowTitle(host, root string) string {
	title, separator := mainWindowTitle, titleSeparator
	if host != "" {
		title, separator = title+separator+host, hostSeparator
	}
	if root == "" {
		return title
	}
	return title + separator + filepath.Base(root)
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
