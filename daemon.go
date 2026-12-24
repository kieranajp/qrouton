package main

import (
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
	"github.com/kieranajp/qrouton/internal/hostos"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/vault"
	"github.com/kieranajp/qrouton/internal/workbench"
)

const (
	helloTimeout = 5 * time.Second
	// restoreInterval is how long a launch can find the daemon unpublished
	// after a cleaner of old temporary files deletes its descriptor.
	restoreInterval = 10 * time.Second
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
	return reply, api.FromStatus(err)
}

// daemon owns the sessions until it is told to stop or hands over.
type daemon struct {
	ports  workbenchPorts
	build  string
	core   *core.Core
	host   *api.InProcess
	remote *api.Remote
	// interactive says the environment in use came from a terminal.
	interactive atomic.Bool

	// mu serialises launches. A settings change waits for a launcher while it
	// holds the config writer, which a launch needs, so it must never take mu.
	mu          sync.Mutex
	browserPort int
	// told is the last notice shown in a window, so each ticket does not repeat it.
	told string

	replaced chan struct{}
	retire   func()
	stopped  chan struct{}
	stop     func()
	// restoreEvery is restoreInterval outside tests.
	restoreEvery time.Duration
}

func newDaemon(p workbenchPorts) *daemon {
	d := &daemon{ports: p, build: api.Build(version), replaced: make(chan struct{}), stopped: make(chan struct{}), restoreEvery: restoreInterval}
	d.interactive.Store(p.spec.Interactive)
	d.retire = sync.OnceFunc(func() { close(d.replaced) })
	d.stop = sync.OnceFunc(func() { close(d.stopped) })
	return d
}

func (p workbenchPorts) daemon() error {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	own := os.Environ()
	environ.Use(agentEnvironment(own, own))
	if child, err := pinBinary(p.bin, api.Build(version)); err != nil {
		log.Printf(pinFailedLogFormat, err)
	} else {
		p.child = child
	}
	d := newDaemon(p)
	defer workbench.Unpublish(p.spec.Socket)
	return d.serve(ctx, d.options(p), workbench.Publish, workbench.Restore)
}

func (d *daemon) options(launcher core.Launcher) core.Options {
	p := d.ports
	return core.Options{
		Root: p.cfg.Root, Config: p.cfg, Launcher: launcher, Scoped: p.spec.Scoped,
		ValidateEditor: p.ValidateEditor, ValidateLaunch: p.ValidateLaunch,
		LinearCommand:     []string{p.bin, "--" + linearIssueFlag},
		LinearEnvironment: []string{linearPromptEnvVar},
		Vault:             core.OpenVault(p.cfg), Ollama: vault.NewOllama(),
		ReplaceHost: d.replaceHost,
		Launched:    d.launched,
		Stopped:     d.stopping,
		Status:      d.status,
	}
}

func (d *daemon) serve(ctx context.Context, opts core.Options, publish, restore func(string) error) error {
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
		if spec := d.ports.spec; spec.Ticket != "" {
			if _, err := workbench.OpenTicket(ctx, socket, spec.Ticket, spec.TicketPrompt); err != nil {
				return err
			}
		}
		d.serveBrowser()
		return publish(socket)
	}()
	if d.host != nil {
		defer d.host.Close()
	}
	if err != nil {
		return err
	}
	pruneBinaries(d.build)
	check := time.NewTicker(d.restoreEvery)
	defer check.Stop()
	for {
		select {
		case <-ctx.Done():
			return nil
		case <-d.replaced:
			d.host.Drain()
			return nil
		case <-d.stopped:
			d.host.Stop()
			return nil
		case <-check.C:
			if err := restore(socket); err != nil {
				log.Printf(restoreFailedLogFormat, err)
			}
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
	}
	return answer, d.stop
}

// status takes no lock a launch holds, so it answers during one.
func (d *daemon) status() workbench.StatusAnswer {
	return workbench.StatusAnswer{Build: d.build, Windows: d.remote.Windows(), Working: d.core.Working()}
}

func (d *daemon) takeUp(req workbench.LaunchRequest) (workbench.LaunchAnswer, func()) {
	answer := workbench.LaunchAnswer{Runner: d.ports.spec.Runner, Windows: d.remote.Windows()}
	successor := environ.Environ()
	if req.Interactive || !d.interactive.Load() {
		environ.Use(agentEnvironment(os.Environ(), req.Env))
		d.interactive.Store(req.Interactive)
		successor = environ.Without(req.Env, linearPromptEnvVar)
	}
	pending, warnings, err := d.core.Settings.Reload()
	answer.Notes = warnings
	if err != nil {
		answer.Notes = append(answer.Notes, fmt.Sprintf(configUnappliedFormat, err))
	}
	older := req.Build != d.build
	if older || pending {
		if req.Ticket {
			// The successor has no window to raise when the ticket reaches it.
			d.remote.Raise()
		}
		err := d.core.HandOver(func(offer func() (string, string)) error { return d.succeed(req.Bin, successor, offer) })
		if err == nil {
			answer.Replaced = true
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
		if pending {
			answer.Notes = append(answer.Notes, rootPendingNotice)
		}
	}
	if note := d.serveBrowser(); note != "" {
		answer.Notes = append(answer.Notes, note)
	}
	return answer, nil
}

// succeed starts the daemon that takes over from this one and waits for it to
// publish. This one keeps its descriptor if the successor never does.
func (d *daemon) succeed(bin string, env []string, offer func() (string, string)) error {
	if !filepath.IsAbs(bin) {
		bin = d.ports.bin
	}
	socket, err := workbench.NewSocketPath()
	if err != nil {
		return err
	}
	next := launch.WorkbenchSpec{Daemon: true, Socket: socket, Runner: d.ports.spec.Runner,
		Scoped: d.ports.spec.Scoped, Interactive: d.interactive.Load()}
	next.Ticket, next.TicketPrompt = offer()
	return launch.Detach(context.Background(), launch.WorkbenchArgv(bin, next), env, socket, workbenchLog(next))
}

// replaceHost applies saved settings that only a fresh daemon can take up.
func (d *daemon) replaceHost(offer func() (string, string)) error {
	ctx, cancel := context.WithTimeout(context.Background(), handoverWait)
	defer cancel()
	err := workbench.WithLaunchLockContext(ctx, func() error {
		if !workbench.Published(d.ports.spec.Socket) {
			return workbench.ErrWorkbenchUnreachable
		}
		return d.succeed(d.ports.bin, config.WithoutOverrides(environ.Environ()), offer)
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
	out := environ.Without(launched, append(config.EnvVars(), linearPromptEnvVar, launch.EditorEnvVar,
		agentevent.QroutonBinEnvVar, agentevent.WorkbenchEnvVar, agentevent.GenerationEnvVar, agentevent.ProviderEnvVar)...)
	for _, name := range config.EnvVars() {
		if value, ok := environ.Lookup(own, name); ok {
			out = workbench.WithEnv(out, name, value)
		}
	}
	return out
}

func childrenDir() string { return filepath.Join(config.CacheDir(), childDirName) }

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
	pinned := filepath.Join(dir, appName+hostos.ExeSuffix)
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
