package main

import (
	"cmp"
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/kieranajp/qrouton/internal/agentevent"
	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/service"
	"github.com/kieranajp/qrouton/internal/vault"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

const (
	helloTimeout = 5 * time.Second
	// handoverWait is short because a launcher that holds the lock may itself
	// be waiting for this daemon to answer.
	handoverWait = 2 * time.Second
	// closingWait outlasts the grace a stopping daemon gives its children.
	closingWait = 10 * time.Second
	// stoppingWait adds a stop's farewell to its windows, and a grace each for
	// tabs and sessions.
	stoppingWait    = 20 * time.Second
	closingInterval = 50 * time.Millisecond

	childDirName = "bin"
	childDirMode = 0o700
	childMode    = 0o755
)

// restoreInterval is how long a launch can find the daemon unpublished after a
// cleaner of old temporary files deletes its descriptor. A new install takes two
// or three of them to be noticed.
var restoreInterval = 10 * time.Second

// daemonWindows checks compatibility before forwarding a ticket or launching
// a desktop.
func daemonWindows(path string) (uint32, error) {
	reply, err := daemonHello(path)
	return reply.GetWindowCount(), err
}

func daemonHello(path string) (*qroutonv1.HelloResponse, error) {
	conn, err := api.DialUnix(path)
	if err != nil {
		return nil, err
	}
	defer conn.Close()
	ctx, cancel := context.WithTimeout(context.Background(), helloTimeout)
	defer cancel()
	reply, err := qroutonv1.NewWorkbenchServiceClient(conn).Hello(ctx, &qroutonv1.HelloRequest{
		Protocol: api.ProtocolVersion, Build: api.Build(version), ClientName: appName,
	})
	if status.Code(err) == codes.FailedPrecondition {
		return reply, &incompatibleError{api.FromStatus(err)}
	}
	return reply, api.FromStatus(err)
}

// daemon owns the sessions until it is told to stop or hands over.
type daemon struct {
	ports  workbenchPorts
	build  string
	core   *core.Core
	host   *api.InProcess
	remote *api.Remote
	// managed says that systemd runs this daemon and starts its successor.
	managed bool
	// restarting says systemd is about to stop this daemon at its own request.
	restarting atomic.Bool
	// interactive says the environment in use came from a terminal.
	interactive atomic.Bool
	// abandon ends any wait for the environment, so that nothing holds up a stop.
	abandon func()

	// mu serialises launches. A settings change waits for a launcher while it
	// holds the config writer, which a launch needs, so it must never take mu.
	mu          sync.Mutex
	browserPort int
	// told is the last notice shown in a window, so each ticket does not repeat it.
	told string

	// ticketLost says a move went ahead without the ticket this daemon held.
	ticketLost bool

	replaced chan struct{}
	retire   func()
	stopped  chan struct{}
	stop     func()
	// restoreEvery is restoreInterval outside tests.
	restoreEvery time.Duration
	installed    *installWatch
	// program is the file this daemon runs from, with no symlink in its path.
	program string
}

func newDaemon(p workbenchPorts) *daemon {
	d := &daemon{ports: p, build: api.Build(version), replaced: make(chan struct{}), stopped: make(chan struct{}), restoreEvery: restoreInterval,
		abandon: func() {}}
	d.installed = watchInstall(p.bin, d.build)
	// Read now, since an update may later put another program at that path.
	d.program, _ = filepath.EvalSymlinks(p.bin)
	d.interactive.Store(p.spec.Interactive)
	d.retire = sync.OnceFunc(func() { close(d.replaced) })
	d.stop = sync.OnceFunc(func() { close(d.stopped) })
	return d
}

func (p workbenchPorts) daemon() error {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	d := newDaemon(p.adopted())
	defer workbench.Unpublish(p.spec.Socket)
	err := d.serve(ctx, d.options(d.ports), workbench.Claim, workbench.Restore)
	if errors.Is(err, workbench.ErrDaemonServing) {
		return &exitError{service.ExitServing, err}
	}
	return err
}

func (d *daemon) options(launcher core.Launcher) core.Options {
	opts := d.bareOptions(launcher)
	opts.Vault, opts.Ollama = core.OpenVault(d.ports.cfg), vault.NewOllama()
	return opts
}

// bareOptions opens nothing on disk and contacts nobody.
func (d *daemon) bareOptions(launcher core.Launcher) core.Options {
	p := d.ports
	return core.Options{
		Version: version,
		Root:    p.cfg.Root, Config: p.cfg, Launcher: launcher, Scoped: p.spec.Scoped,
		ValidateEditor: p.ValidateEditor, ValidateLaunch: p.ValidateLaunch,
		LinearCommand:     []string{p.bin, "--" + linearIssueFlag},
		LinearEnvironment: []string{linearPromptEnvVar},
		ReplaceHost:       d.replaceHost,
		Launched:          d.launched,
		Stopped:           d.stopping,
		Restarted:         d.restart,
		Status:            d.status,
	}
}

func (d *daemon) serve(ctx context.Context, opts core.Options, publish func(socket string, first func() error) error, restore func(string) error) error {
	hub := api.NewHub()
	remote := api.NewRemote(hub)
	socket := d.ports.spec.Socket
	d.mu.Lock()
	err := func() error {
		defer d.mu.Unlock()
		d.remote, d.core = remote, core.New(opts, remote, hub)
		host, err := api.Serve(d.core, remote, socket, d.build)
		if err != nil {
			return err
		}
		d.host = host
		path := workbench.GRPCPath(socket)
		if err := host.ServeUnix(path); err != nil {
			return err
		}
		if _, err := daemonWindows(path); err != nil {
			return err
		}
		return publish(socket, func() error {
			if ctx.Err() != nil {
				return ctx.Err()
			}
			// Before a window can find this daemon and start one of them.
			if err := d.reopen(); err != nil {
				return err
			}
			if spec := d.ports.spec; spec.Ticket != "" {
				if _, err := workbench.OpenTicket(ctx, socket, spec.Ticket, spec.TicketPrompt); err != nil {
					return err
				}
			}
			d.serveBrowser()
			return ctx.Err()
		})
	}()
	if d.host != nil {
		defer d.host.Close()
	}
	defer d.abandon()
	if err != nil && ctx.Err() == nil {
		return err
	}
	if err != nil {
		// Told to stop before it served, which publishing would have hidden.
		return nil
	}
	// A managed daemon may yet fail, and the one it took over from then needs its copy.
	pruned := !d.managed
	if pruned {
		pruneBinaries(d.build)
	}
	check := time.NewTicker(d.restoreEvery)
	defer check.Stop()
	watching, unwatch := context.WithCancel(ctx)
	var looks sync.WaitGroup
	defer func() { unwatch(); looks.Wait() }()
	for {
		select {
		case <-ctx.Done():
			d.abandon()
			if d.restarting.Load() {
				select {
				case <-d.replaced:
				case <-time.After(answerWait):
				}
				d.host.Drain()
			}
			return nil
		case <-d.replaced:
			d.abandon()
			d.host.Drain()
			return nil
		case <-d.stopped:
			d.abandon()
			d.host.Stop()
			return nil
		case <-check.C:
			if !pruned && workbench.Published(socket) {
				pruned = true
				pruneBinaries(d.build)
			}
			if err := restore(socket); err != nil {
				log.Printf(restoreFailedLogFormat, err)
			}
			looks.Go(func() { d.installed.look(watching, d.core.Updates.SetInstalled) })
		}
	}
}

// launched is another launch finding this daemon. It takes up a terminal's
// environment and any hand edit to config.json, then gives way to the
// launcher's build if nothing would be lost.
func (d *daemon) launched(req workbench.LaunchRequest) (workbench.LaunchAnswer, func()) {
	d.mu.Lock()
	defer d.mu.Unlock()
	answer, then := d.takeUp(req)
	// Nobody reads what another program's launch prints.
	text := strings.Join(answer.Notes, "\n\n")
	if text == "" {
		d.told = ""
	} else if text != d.told && req.Ticket && !req.Interactive && answer.Windows != 0 {
		d.told = text
		d.remote.Notice(text)
	}
	return answer, then
}

// stopping answers qrouton possess stop. Unforced, it goes through the check a
// handover makes, which leaves admission shut behind it.
func (d *daemon) stopping(req workbench.StopRequest) (workbench.StopAnswer, func()) {
	answer := workbench.StopAnswer{Windows: d.remote.Windows()}
	if !req.Force {
		if err := d.core.HandOver(func(func() (string, string)) error { return nil }); err != nil {
			return workbench.StopAnswer{Refused: err.Error()}, nil
		}
	} else if err := workbench.DropReopen(); err != nil {
		log.Printf(dropListLogFormat, err)
	}
	return answer, d.stop
}

func (d *daemon) wasStopped() bool {
	select {
	case <-d.stopped:
		return true
	default:
		return false
	}
}

// status takes no lock a launch holds, so it answers during one.
func (d *daemon) status() workbench.StatusAnswer {
	update := d.core.Updates.State()
	reopening, unopened := d.core.Reopened()
	return workbench.StatusAnswer{Build: d.build, Program: d.program, Windows: d.remote.Windows(), Working: d.core.Working(),
		Installed: update.Installed, Problem: update.Problem, Reopening: reopening, Unopened: unopened}
}

func (d *daemon) takeUp(req workbench.LaunchRequest) (workbench.LaunchAnswer, func()) {
	answer := workbench.LaunchAnswer{Runner: d.ports.spec.Runner, Windows: d.remote.Windows()}
	next := successor{bin: req.Bin, env: environ.Now(), build: req.Build, move: req.Move}
	// Before the config is reloaded, so that nobody who holds that up can still be
	// waiting for an environment.
	if req.Interactive || !d.managed && !d.interactive.Load() {
		d.adopt(req.Env)
		d.interactive.Store(req.Interactive)
		next.env = environ.Without(req.Env, linearPromptEnvVar)
	}
	pending, warnings, err := d.core.Settings.Reload()
	answer.Notes = warnings
	if err != nil {
		answer.Notes = append(answer.Notes, fmt.Sprintf(configUnappliedFormat, err))
	}
	older, move := req.Build != d.build, req.Move && !d.managed
	replace := older || pending || move
	if replace && d.managed {
		var note string
		if replace, note = d.restartsFor(req); !replace {
			if older {
				answer.Notes = append(answer.Notes, note)
			}
			if pending {
				answer.Notes = append(answer.Notes, rootPendingNotice)
			}
		}
	}
	if replace {
		if req.Ticket {
			// The successor has no window to raise when the ticket reaches it.
			d.remote.Raise()
		}
		d.ticketLost = false
		err := d.core.Replace(core.KeepWork, func(offer func() (string, string)) error { return d.succeed(next, offer) })
		if err == nil {
			answer.Replaced, answer.Managed = true, d.managed
			if d.ticketLost {
				answer.Notes = append(answer.Notes, ticketLostNotice)
			}
			if req.Protocol != api.ProtocolVersion {
				answer.Windows = 0
			}
			return answer, d.retire
		}
		if !errors.Is(err, core.ErrHostBusy) {
			answer.Notes = append(answer.Notes, fmt.Sprintf(successorFailedFormat, err))
		}
		if older {
			answer.Notes = append(answer.Notes, olderBuildNotice)
		}
		if older && errors.Is(err, core.ErrHostBusy) {
			d.installed.launched(cmp.Or(req.Bin, d.ports.bin), req.Build, d.core.Updates.SetInstalled)
		}
		if pending {
			answer.Notes = append(answer.Notes, rootPendingNotice)
		}
	}
	if note := d.serveBrowser(); note != "" {
		answer.Notes = append(answer.Notes, note)
	}
	return answer, nil
}

func (d *daemon) adopt(env []string) { environ.Use(agentEnvironment(os.Environ(), env)) }

// successor is the daemon a launch wants in place of this one.
type successor struct {
	bin, build string
	env        []string
	// move has systemd start it.
	move bool
}

// succeed brings up the daemon that takes over from this one.
func (d *daemon) succeed(next successor, offer func() (string, string)) error {
	switch {
	case d.managed:
		return d.restartService(offer)
	case next.move:
		return d.moveToService(next, offer)
	default:
		return d.detachSuccessor(next.bin, next.env, "", offer)
	}
}

// detachSuccessor starts a detached daemon and waits for it to publish. This one
// keeps its descriptor if the successor never does.
func (d *daemon) detachSuccessor(bin string, env []string, reopens string, offer func() (string, string)) error {
	if !filepath.IsAbs(bin) {
		bin = d.ports.bin
	}
	socket, err := workbench.NewSocketPath()
	if err != nil {
		return err
	}
	next := launch.WorkbenchSpec{Daemon: true, Socket: socket, Runner: d.ports.spec.Runner,
		Scoped: d.ports.spec.Scoped, Interactive: d.interactive.Load(), Reopens: reopens}
	next.Ticket, next.TicketPrompt = offer()
	return startDetached(context.Background(), bin, next, env)
}

// replaceHost applies saved settings that only a fresh daemon can take up.
func (d *daemon) replaceHost(offer func() (string, string)) error {
	ctx, cancel := context.WithTimeout(context.Background(), handoverWait)
	defer cancel()
	err := workbench.WithLaunchLockContext(ctx, func() error {
		if !workbench.Published(d.ports.spec.Socket) {
			return workbench.ErrWorkbenchUnreachable
		}
		return d.succeed(successor{bin: d.ports.bin, build: d.build, env: config.WithoutOverrides(environ.Now())}, offer)
	})
	if errors.Is(err, context.DeadlineExceeded) {
		return core.ErrHostBusy
	}
	if err == nil {
		d.retire()
	}
	return err
}

// serveBrowser opens the session start endpoint once config lists an origin.
func (d *daemon) serveBrowser() (note string) {
	port := d.ports.cfg.Snapshot().BrowserStart.EffectivePort()
	if d.browserPort != 0 {
		if port != d.browserPort {
			return browserPortNotice
		}
		return ""
	}
	serveBrowser(d.ports.cfg, func(cfg *config.Config, port int) error {
		d.browserPort = port
		return d.host.ServeBrowser(cfg, port)
	})
	return ""
}

func serveBrowser(cfg *config.Config, serve func(*config.Config, int) error) {
	if snapshot := cfg.Snapshot(); snapshot != nil && snapshot.BrowserStart.Enabled() {
		if err := serve(cfg, snapshot.BrowserStart.EffectivePort()); err != nil {
			log.Printf(browserStartLogFormat, err)
		}
	}
}

// agentEnvironment is what agents inherit from a launch. The variables that
// say which workbench this is stay the daemon's, and a launch made from inside
// a session or for one ticket leaves nothing of either behind.
func agentEnvironment(own, launched []string) []string {
	out := environ.Without(launched, append(config.EnvVars(), linearPromptEnvVar, launch.EditorEnvVar, launch.InteractiveEnvVar,
		agentevent.QroutonBinEnvVar, agentevent.WorkbenchEnvVar, agentevent.GenerationEnvVar, agentevent.ProviderEnvVar)...)
	for _, name := range config.EnvVars() {
		if value, ok := environ.Lookup(own, name); ok {
			out = workbench.WithEnv(out, name, value)
		}
	}
	return out
}

func childrenDir() string { return filepath.Join(config.CacheDir(), childDirName) }

var pinDaemonBinary = pinBinary

// pinBinary keeps a copy of the running build for the daemon's children, which
// must speak its control protocol after an install replaces bin.
func pinBinary(bin, build string) (string, error) {
	source, err := os.Open(bin)
	if err != nil {
		return "", err
	}
	defer source.Close()
	dir := filepath.Join(childrenDir(), filepath.Base(build))
	if err := os.MkdirAll(dir, childDirMode); err != nil {
		return "", err
	}
	staged, err := os.CreateTemp(dir, appName+"-")
	if err != nil {
		return "", err
	}
	defer os.Remove(staged.Name())
	_, err = io.Copy(staged, source)
	if err := errors.Join(err, staged.Chmod(childMode), staged.Close()); err != nil {
		return "", err
	}
	pinned := filepath.Join(dir, appName)
	return pinned, os.Rename(staged.Name(), pinned)
}

// pruneBinaries drops the copies of builds whose daemon has gone. It runs once
// this daemon is published, since until then an older one may carry on.
func pruneBinaries(build string) {
	entries, _ := os.ReadDir(childrenDir())
	for _, entry := range entries {
		if entry.Name() != filepath.Base(build) {
			_ = os.RemoveAll(filepath.Join(childrenDir(), entry.Name()))
		}
	}
}
