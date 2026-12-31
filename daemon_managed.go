package main

import (
	"bytes"
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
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

// daemonCheckWait bounds the check of a build that may hang.
var daemonCheckWait = 10 * time.Second

const (
	// checkFarewell is how long a check told to stop has to clear up.
	checkFarewell = 500 * time.Millisecond
	// reclaimWait leaves a launcher time to hear that its move failed.
	reclaimWait = 3 * time.Second
	// answerWait is how long a restarting daemon lets its launcher's answer go
	// out once systemd has told it to stop.
	answerWait = 2 * time.Second
)

// moveWait ends before the launcher that asked for the move gives up on its answer.
var moveWait = 22 * time.Second

// daemonCommand is the daemon as systemd starts it, with no launcher to choose
// its socket or probe for scopes. A running daemon checks any new build with it.
var daemonCommand = &cli.Command{
	Name:  service.DaemonSubcommand,
	Usage: daemonUsage,
	Flags: []cli.Flag{&cli.BoolFlag{Name: checkFlag, Usage: checkFlagUsage}},
	Action: func(c *cli.Context) error {
		if c.Bool(checkFlag) {
			return checkDaemon(c.Context, c.App.Writer)
		}
		if !service.Supported {
			return errDaemonService
		}
		return managedDaemon()
	},
}

// checkAnswer is what a build says of itself. Daemons of other releases read it,
// so a field may be added but never renamed.
type checkAnswer struct {
	Build    string `json:"build"`
	Protocol uint32 `json:"protocol"`
	// Unfinished says that the window installed with it is of another build.
	Unfinished bool `json:"unfinished,omitempty"`
	// Reopens says that this build takes up the sessions a restart stopped.
	Reopens bool `json:"reopens,omitempty"`
}

// checkDaemon says which build this is, then shows that it starts.
func checkDaemon(ctx context.Context, out io.Writer) error {
	answer := checkAnswer{Build: api.Build(version), Protocol: api.ProtocolVersion, Unfinished: !companionAgrees(ctx), Reopens: true}
	if err := json.NewEncoder(out).Encode(answer); err != nil {
		return err
	}
	return rehearse(ctx)
}

// rehearse starts a daemon on sockets of its own and stops where it would
// publish, so that one already running is not disturbed.
func rehearse(ctx context.Context) error {
	ctx, stop := signal.NotifyContext(ctx, os.Interrupt, syscall.SIGTERM)
	defer stop()
	sockets, err := workbench.SocketDirectory()
	if err != nil {
		return err
	}
	cfg, err := managedConfig()
	if err != nil {
		return err
	}
	bin, err := os.Executable()
	if err != nil {
		return err
	}
	// Below the socket directory, a launcher does not take the socket for an old daemon's.
	dir, err := os.MkdirTemp(sockets, rehearsalDirPattern)
	if err != nil {
		return err
	}
	defer os.RemoveAll(dir)
	// A start that hangs is told to stop, and must still clear up.
	defer context.AfterFunc(ctx, func() {
		_ = os.RemoveAll(dir)
		os.Exit(1)
	})()
	d := newDaemon(workbenchPorts{cfg: cfg, bin: bin, spec: launch.WorkbenchSpec{Daemon: true, Socket: filepath.Join(dir, rehearsalSocket)}})
	err = d.serve(ctx, d.rehearsalOptions(), func(string, func() error) error { return errRehearsed }, nil)
	if errors.Is(err, errRehearsed) {
		return nil
	}
	return err
}

func (d *daemon) rehearsalOptions() core.Options {
	opts := d.bareOptions(d.ports)
	opts.Rehearsal = true
	return opts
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
		cancel()
		markTerminated(socket)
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
	if err := workbench.MarkStoppedBy(socket); err != nil {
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
	if _, err := checkBuild(context.Background(), state.Binary); err != nil {
		return fmt.Errorf("%w: %w", errBuildUnfit, err)
	}
	d.restarting.Store(true)
	if err := service.Restart(context.Background()); err != nil {
		d.restarting.Store(false)
		return err
	}
	return nil
}

// checkBuild has the program at bin say what it is and show that it starts. The
// answer may name the build even where the error says that it does not.
func checkBuild(ctx context.Context, bin string) (checkAnswer, error) {
	ctx, cancel := context.WithTimeout(ctx, daemonCheckWait)
	defer cancel()
	cmd := exec.CommandContext(ctx, bin, launch.InternalCommand, service.DaemonSubcommand, "--"+checkFlag)
	var said, complaint bytes.Buffer
	cmd.Stdout, cmd.Stderr = &said, &complaint
	cmd.Cancel = func() error { return cmd.Process.Signal(syscall.SIGTERM) }
	cmd.WaitDelay = checkFarewell
	err := cmd.Run()
	var answer checkAnswer
	unnamed := json.NewDecoder(&said).Decode(&answer) != nil || answer.Build == ""
	switch {
	case errors.Is(ctx.Err(), context.DeadlineExceeded):
		return answer, errCheckSlow
	case unnamed && (err == nil || strings.Contains(complaint.String(), noSuchDaemonCommand)):
		return answer, errNoCheck
	case err != nil:
		return answer, errors.New(cmp.Or(lastComplaint(complaint.String()), err.Error()))
	}
	return answer, nil
}

// lastComplaint is qrouton's own error, or the first line of anything else.
func lastComplaint(text string) string {
	if at := strings.LastIndex(text, logPrefix+" "); at >= 0 {
		return strings.TrimSpace(text[at+len(logPrefix):])
	}
	line, _, _ := strings.Cut(strings.TrimSpace(text), "\n")
	return line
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
	if child, err := pinDaemonBinary(p.bin, api.Build(version)); err != nil {
		log.Printf(pinFailedLogFormat, err)
	} else {
		p.child = child
	}
	return p
}
