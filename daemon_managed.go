package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"os"
	"os/exec"
	"os/signal"
	"strings"
	"sync/atomic"
	"syscall"
	"time"

	environmentcmd "github.com/kieranajp/qrouton/cmd/environment"
	"github.com/kieranajp/qrouton/internal/api"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/service"
	"github.com/kieranajp/qrouton/internal/shellenv"
	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/urfave/cli/v2"
)

const (
	// daemonCheckWait bounds the check of a build that may hang.
	daemonCheckWait = 5 * time.Second
	// reclaimWait leaves a launcher time to hear that its move failed.
	reclaimWait = 3 * time.Second
	// answerWait is how long a restarting daemon lets its launcher's answer go
	// out once systemd has told it to stop.
	answerWait = 2 * time.Second
)

// moveWait ends before the launcher that asked for the move gives up on its answer.
var moveWait = 22 * time.Second

// daemonCommand is the daemon as systemd starts it, with no launcher to choose
// its socket or probe for scopes.
var daemonCommand = &cli.Command{
	Name:  service.DaemonSubcommand,
	Usage: daemonUsage,
	Flags: []cli.Flag{&cli.BoolFlag{Name: checkFlag, Usage: checkFlagUsage}},
	Action: func(c *cli.Context) error {
		if c.Bool(checkFlag) {
			return checkDaemon(c.App.Writer)
		}
		return managedDaemon()
	},
}

// checkDaemon shows that this build runs and accepts the config, short of
// opening a socket.
func checkDaemon(out io.Writer) error {
	if _, err := workbench.SocketDirectory(); err != nil {
		return err
	}
	if _, err := managedConfig(); err != nil {
		return err
	}
	_, err := fmt.Fprintln(out, daemonChecked)
	return err
}

// managedConfig tells a config.json that a retry cannot fix from a sessions
// folder that may turn up.
func managedConfig() (*config.Config, error) {
	if err := config.Check(); err != nil {
		return nil, &exitError{service.ExitConfig, err}
	}
	return config.Load()
}

func managedDaemon() error {
	notify := os.Getenv(notifySocketEnvVar)
	_ = os.Unsetenv(notifySocketEnvVar)
	socket, err := workbench.NewSocketPath()
	if err != nil {
		return err
	}
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	var terminated atomic.Bool
	signals := make(chan os.Signal, 1)
	signal.Notify(signals, os.Interrupt, syscall.SIGTERM)
	go func() {
		<-signals
		terminated.Store(true)
		markTerminated(socket)
		cancel()
	}()

	cfg, err := managedConfig()
	if err != nil {
		return err
	}
	warnConfig(cfg)
	bin, err := os.Executable()
	if err != nil {
		return err
	}
	spec := launch.WorkbenchSpec{Daemon: true, Socket: socket, Scoped: userscope.Available()}
	warnUnscoped(spec)
	d := newDaemon(workbenchPorts{cfg: cfg, bin: bin, spec: spec, env: os.Environ()}.adopted())
	d.managed = true
	looking, abandon := context.WithCancel(context.Background())
	defer abandon()
	d.abandon = abandon
	d.adopt(shellenv.WithoutSystemd(os.Environ()))
	environ.Install(looking, d.ports.shellEnvironment)
	defer workbench.Unpublish(socket)
	err = d.serve(ctx, d.options(d.ports), func(socket string, first func() error) error { return publishManaged(socket, notify, first) }, workbench.RestoreManaged)
	switch {
	case errors.Is(err, workbench.ErrDaemonServing):
		return &exitError{service.ExitServing, err}
	case err != nil:
		return err
	case terminated.Load() && !d.wasStopped():
		// Publishing may have taken back the mark made as the signal came.
		markTerminated(socket)
		return &exitError{service.ExitTerminated, errTerminated}
	}
	return nil
}

// shellEnvironment is what agents start in until a terminal's launch brings its own.
func (p workbenchPorts) shellEnvironment(ctx context.Context) ([]string, error) {
	env, err := shellenv.Resolve(ctx, environmentcmd.Line(p.childBin()))
	if err != nil {
		home, _ := os.UserHomeDir()
		path, _ := environ.Lookup(env, pathEnvVar)
		env = workbench.WithEnv(env, pathEnvVar, withToolDirectories(home, path))
	}
	return agentEnvironment(os.Environ(), env), err
}

// markTerminated tells windows that systemd may have been asked to stop the
// daemon. If it starts another instead, that one's publishing takes this back.
func markTerminated(socket string) {
	if d, err := workbench.Look(); err == nil && d.GRPC != "" && d.Socket != socket {
		return
	}
	if err := workbench.MarkStopped(); err != nil {
		log.Printf(markFailedLogFormat, err)
	}
}

// publishManaged tells systemd the daemon is ready once both its sockets are
// known to answer. A launcher tidying up can remove one as it is being bound.
func publishManaged(socket, notify string, first func() error) error {
	if err := workbench.ClaimManaged(socket, first); err != nil {
		return err
	}
	if !workbench.Answered(socket) || !workbench.Answered(workbench.GRPCPath(socket)) {
		return errSocketsGone
	}
	if notify == "" {
		return nil
	}
	conn, err := net.Dial("unixgram", notify)
	if err != nil {
		return err
	}
	defer conn.Close()
	_, err = conn.Write([]byte(notifyReady))
	return err
}

// restartService has systemd replace this daemon with the service's program. The
// successor starts only once this one has gone, so an unclaimed ticket would be lost.
func (d *daemon) restartService(offer func() (string, string)) error {
	if ticket, _ := offer(); ticket != "" {
		return core.ErrHostBusy
	}
	state, err := service.Query(context.Background())
	if err != nil {
		return err
	}
	if !state.Ours() || state.Binary == "" {
		return errServiceGone
	}
	if err := checkBuild(state.Binary); err != nil {
		return err
	}
	d.restarting.Store(true)
	if err := service.Restart(context.Background()); err != nil {
		d.restarting.Store(false)
		return err
	}
	return nil
}

func checkBuild(bin string) error {
	ctx, cancel := context.WithTimeout(context.Background(), daemonCheckWait)
	defer cancel()
	cmd := exec.CommandContext(ctx, bin, launch.InternalCommand, service.DaemonSubcommand, "--"+checkFlag)
	cmd.WaitDelay = closingInterval
	out, err := cmd.Output()
	if ctx.Err() != nil {
		return fmt.Errorf("%w: %w", errBuildUnfit, ctx.Err())
	}
	var exited *exec.ExitError
	if errors.As(err, &exited) {
		return fmt.Errorf("%w: %s", errBuildUnfit, strings.TrimSpace(string(exited.Stderr)))
	}
	if err != nil || strings.TrimSpace(string(out)) != daemonChecked {
		return errors.Join(errBuildUnfit, err)
	}
	return nil
}

// moveToService has systemd start the daemon that takes over from this one. This
// one keeps its descriptor if the service never publishes.
func (d *daemon) moveToService(next successor, offer func() (string, string)) error {
	own := d.ports.spec.Socket
	if err := workbench.BeginHandingOver(own); err != nil {
		return err
	}
	ctx, cancel := context.WithTimeout(context.Background(), moveWait)
	defer cancel()
	startErr := service.Start(ctx)
	taker, err := workbench.EndHandingOver(own)
	if err == nil && taker != "" {
		if err = d.brief(taker, next, offer); err == nil {
			return nil
		}
		// The service may have died since, which leaves this daemon to carry on.
		if taker, _ = workbench.EndHandingOver(own); taker != "" {
			log.Printf(briefFailedLogFormat, err)
			return nil
		}
	}
	return d.reclaim(errors.Join(startErr, err))
}

// brief gives the daemon at socket what a detached successor would start with.
func (d *daemon) brief(socket string, next successor, offer func() (string, string)) error {
	launching, cancel := context.WithTimeout(context.Background(), handoverWait)
	defer cancel()
	_, err := workbench.Launch(launching, socket, workbench.LaunchRequest{Build: next.build, Protocol: api.ProtocolVersion,
		Bin: next.bin, Env: next.env, Interactive: d.interactive.Load()})
	if ticket, prompt := offer(); ticket != "" {
		opening, cancel := context.WithTimeout(context.Background(), handoverWait)
		defer cancel()
		_, lost := workbench.OpenTicket(opening, socket, ticket, prompt)
		d.ticketLost, err = lost != nil, errors.Join(err, lost)
	}
	return err
}

// reclaim ends a move that failed. It calls off any restart systemd has planned
// and forgets the failure, since this daemon carries on.
func (d *daemon) reclaim(cause error) error {
	ctx, cancel := context.WithTimeout(context.Background(), reclaimWait)
	defer cancel()
	state, _ := service.Query(ctx)
	_ = service.QueueStop(ctx)
	// A hung program outlives this answer, and the unit fails only once it has gone.
	go func() {
		ctx, cancel := context.WithTimeout(context.Background(), serviceWait)
		defer cancel()
		_, _ = service.Settle(ctx, func(s service.State) bool { return !s.Moving() })
		service.ClearFailure(ctx)
	}()
	return serviceFailure(state, cause)
}

// restartsFor reports whether systemd may replace this daemon for a launch, which
// must be of the service's own program and able to wait for the next daemon.
func (d *daemon) restartsFor(req workbench.LaunchRequest) (ok bool, note string) {
	state, err := service.Query(context.Background())
	switch {
	case err == nil && state.Ours() && state.Binary != req.Bin:
		return false, fmt.Sprintf(otherServiceFormat, d.build)
	case err != nil || !req.Waits:
		return false, olderBuildNotice
	}
	return true, ""
}

// adopted makes this process's environment the one agents start in, and keeps a
// copy of its build for them.
func (p workbenchPorts) adopted() workbenchPorts {
	own := os.Environ()
	environ.Use(agentEnvironment(own, own))
	if child, err := pinBinary(p.bin, api.Build(version)); err != nil {
		log.Printf(pinFailedLogFormat, err)
	} else {
		p.child = child
	}
	return p
}
