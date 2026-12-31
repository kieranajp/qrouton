package main

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"syscall"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/service"
	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/urfave/cli/v2"
)

var possessCommand = &cli.Command{
	Name:        possessName,
	Usage:       possessUsage,
	Description: possessDescription,
	Action:      possess,
	Subcommands: append([]*cli.Command{{
		Name:        possessStatusName,
		Usage:       possessStatusUsage,
		Description: possessStatusDescription,
		Flags:       []cli.Flag{&cli.BoolFlag{Name: jsonFlag, Usage: statusJSONUsage}},
		Action:      possessStatus,
	}, {
		Name:   possessStopName,
		Usage:  possessStopUsage,
		Flags:  []cli.Flag{&cli.BoolFlag{Name: forceFlag, Usage: forceFlagUsage}},
		Action: possessStop,
	}, {
		Name:        possessRestartName,
		Usage:       possessRestartUsage,
		Description: possessRestartDescription,
		Flags: []cli.Flag{&cli.BoolFlag{Name: forceFlag, Usage: restartForceUsage},
			&cli.BoolFlag{Name: jsonFlag, Usage: restartJSONUsage}},
		Action: possessRestart,
	}}, onlyWithService(&cli.Command{
		Name:        possessEnableName,
		Usage:       possessEnableUsage,
		Description: possessEnableDescription,
		Action:      possessEnable,
	}, &cli.Command{
		Name:   possessDisableName,
		Usage:  possessDisableUsage,
		Action: possessDisable,
	})...),
}

// fault is one thing that would stop a daemon here being of use, and the one
// command that puts it right.
type fault struct {
	Problem, Fix string
}

// possessFaults is found before a daemon is contacted, since that sends it this
// environment. It makes what a daemon needs, so nothing passes that cannot be made.
func possessFaults() []*fault {
	_, directory := workbench.SocketDirectory()
	_, settings := config.Load()
	return faults(directory, settings)
}

func faults(directory, settings error) []*fault {
	return present(socketDirectoryFault(directory), configFault(settings), lingerFault(), loginPathFault())
}

func present(found ...*fault) []*fault {
	return slices.DeleteFunc(found, func(f *fault) bool { return f == nil })
}

func possess(c *cli.Context) error {
	if arg := c.Args().First(); arg != "" {
		return fmt.Errorf(unknownPossessFormat, errUnknownCommand, arg)
	}
	if found := possessFaults(); len(found) > 0 {
		report(os.Stderr, found)
		return errNotPossessed
	}
	return withService(c.Context, func(state service.State) error {
		enabled, err := enableOnce(c.Context, state)
		if err != nil {
			fmt.Fprintf(c.App.Writer, serviceNotSetUpFormat, err)
		}
		if enabled {
			fmt.Fprintln(c.App.Writer, serviceEnabledText)
			if state, err = service.Query(c.Context); err != nil {
				return err
			}
		}
		return possessLocked(c, state)
	})
}

// enableOnce has systemd run a release's daemon the first time it is used here.
// It never decides again, nor after anyone has turned the service on or off.
func enableOnce(ctx context.Context, state service.State) (enabled bool, err error) {
	if !state.Manager || serviceChosen() {
		return false, nil
	}
	if state.Masked || state.Linked || state.Owner != service.OwnerNone || state.Up() {
		_ = recordServiceChoice()
		return false, nil
	}
	if version == "" {
		return false, nil
	}
	if config.RootOverridden() || config.OrgsOverridden() {
		return false, errServiceOverrides
	}
	// The check above says nothing where systemd is too old to scope agents.
	if !userscope.Lingers() {
		return false, errServiceLinger
	}
	bin, err := os.Executable()
	if err != nil {
		return false, err
	}
	// Recorded first, since a choice that cannot be kept must not be made.
	if err := recordServiceChoice(); err != nil {
		return false, err
	}
	if err := service.Enable(ctx, bin); err != nil {
		return false, errors.Join(err, os.Remove(serviceChoicePath()))
	}
	return true, nil
}

func report(out io.Writer, found []*fault) {
	for _, f := range found {
		fmt.Fprintf(out, faultFormat, f.Problem, f.Fix)
	}
}

func possessStatus(c *cli.Context) error {
	if arg := c.Args().First(); arg != "" {
		return fmt.Errorf(unknownPossessFormat, errUnknownCommand, arg)
	}
	found, err := findDaemon(c.Context)
	if c.Bool(jsonFlag) {
		return errors.Join(json.NewEncoder(c.App.Writer).Encode(found), err)
	}
	found.write(c.App.Writer)
	reportService(c.Context, c.App.Writer)
	wrong := faults(workbench.CheckSocketDirectory(), config.Check())
	report(c.App.Writer, wrong)
	if len(wrong) == 0 {
		fmt.Fprintln(c.App.Writer, checksPassed)
	}
	return err
}

// daemonReport is what possess status knows of the daemon. Other programs read
// it as JSON, so a field may be added but never renamed.
type daemonReport struct {
	Daemon string `json:"daemon"`
	// Own is the build of the qrouton that asked.
	Own     string `json:"own_build"`
	Build   string `json:"build,omitempty"`
	Windows uint32 `json:"windows"`
	// Working is absent when the daemon is too old to say.
	Working   *bool  `json:"working,omitempty"`
	Installed string `json:"installed,omitempty"`
	Problem   string `json:"problem,omitempty"`
	// Silent is why a running daemon said nothing.
	Silent string `json:"silent,omitempty"`
}

// findDaemon returns an error when no daemon is running.
func findDaemon(ctx context.Context) (daemonReport, error) {
	found := daemonReport{Own: api.Build(version)}
	discovery, err := workbench.Look()
	switch {
	case err != nil:
		found.Daemon = daemonStateUnreadable
		return found, errNoDaemon
	case discovery.Legacy:
		found.Daemon = daemonStateLegacy
		return found, errNoDaemon
	case discovery.Socket == "":
		found.Daemon = daemonStateAbsent
		return found, errNoDaemon
	}
	found.Daemon = daemonStateRunning
	status, err := workbench.Status(ctx, discovery.Socket)
	if err == nil {
		found.Build, found.Windows, found.Working = status.Build, status.Windows, &status.Working
		found.Installed, found.Problem = status.Installed, status.Problem
		return found, nil
	}
	// A daemon from before the status operation still says this much.
	hello, err := daemonHello(discovery.GRPC)
	if err != nil {
		found.Silent = err.Error()
		return found, nil
	}
	found.Build, found.Windows = hello.GetBuild(), hello.GetWindowCount()
	return found, nil
}

func (r daemonReport) write(out io.Writer) {
	fmt.Fprintln(out, daemonStateText[r.Daemon])
	switch {
	case r.Daemon != daemonStateRunning:
		return
	case r.Silent != "":
		fmt.Fprintf(out, daemonSilentFormat, r.Silent)
		return
	case r.Build == r.Own:
		fmt.Fprintf(out, sameBuildFormat, r.Own)
	default:
		fmt.Fprintf(out, otherBuildFormat, r.Build, r.Own)
	}
	work := workUnknown
	if r.Working != nil {
		work = workIdle
		if *r.Working {
			work = workRunning
		}
	}
	fmt.Fprintf(out, windowsAndWorkFormat, r.Windows, work)
	if r.Problem != "" {
		fmt.Fprintf(out, installedUnfitFormat, cmp.Or(r.Installed, installedUnnamed), r.Problem)
	} else if r.Installed != "" {
		fmt.Fprintf(out, installedFormat, r.Installed)
	}
}

func possessLocked(c *cli.Context, state service.State) error {
	bin, err := os.Executable()
	if err != nil {
		return err
	}
	serves, note := serviceServes(state, bin)
	// Someone ran this for its environment, whether or not ssh gave them a terminal.
	p := presence{interactive: true, waits: state.Manager, move: serves}
	discovery, _, err := takeRunning(c.Context, p)
	if err != nil {
		return err
	}
	if discovery.Socket == "" && serves {
		if discovery, err = startService(c.Context, ""); err != nil {
			return fmt.Errorf("%w; %s", err, serviceUndoHint)
		}
		// If the service gave way to another daemon, this launch settles for that.
		answer, err := presentLaunch(discovery.Socket, presence{interactive: true})
		if err != nil {
			return err
		}
		reportLaunchNotes(os.Stderr, answer.Notes)
	}
	if discovery.Socket != "" {
		if discovery.GRPC == "" {
			return errWorkbenchRunning
		}
		if _, err := reachable(discovery); err != nil {
			return err
		}
		fmt.Fprintf(c.App.Writer, possessedFormat, daemonLog(discovery.Socket))
		if serves && !discovery.Managed {
			fmt.Fprintln(c.App.Writer, serviceLaterText)
		}
		return nil
	}
	spec, err := freshDaemon()
	if err != nil {
		return err
	}
	spec.Scoped, spec.Interactive = userscope.Available(), true
	if err := startDaemon(bin, spec, os.Environ()); err != nil {
		return err
	}
	fmt.Fprintf(c.App.Writer, possessedFormat, workbenchLog(spec))
	if note != "" {
		fmt.Fprintln(c.App.Writer, note)
	}
	return nil
}

func possessEnable(c *cli.Context) error {
	if arg := c.Args().First(); arg != "" {
		return fmt.Errorf(unknownPossessFormat, errUnknownCommand, arg)
	}
	if config.RootOverridden() || config.OrgsOverridden() {
		return errServiceOverrides
	}
	_, directory := workbench.SocketDirectory()
	_, settings := config.Load()
	if found := present(socketDirectoryFault(directory), configFault(settings)); len(found) > 0 {
		report(os.Stderr, found)
		return errNotPossessed
	}
	bin, err := os.Executable()
	if err != nil {
		return err
	}
	return withService(c.Context, func(service.State) error {
		if err := service.Enable(c.Context, bin); err != nil {
			return err
		}
		if err := recordServiceChoice(); err != nil {
			return err
		}
		fmt.Fprintln(c.App.Writer, serviceEnabledText)
		state, err := service.Query(c.Context)
		if err != nil {
			return err
		}
		return possessLocked(c, state)
	})
}

func possessDisable(c *cli.Context) error {
	if arg := c.Args().First(); arg != "" {
		return fmt.Errorf(unknownPossessFormat, errUnknownCommand, arg)
	}
	return workbench.WithLaunchLockContext(c.Context, func() error {
		if err := recordServiceChoice(); err != nil {
			return err
		}
		if err := service.Disable(c.Context); err != nil {
			return err
		}
		fmt.Fprintln(c.App.Writer, serviceDisabledText)
		return nil
	})
}

func serviceChoicePath() string {
	return filepath.Join(filepath.Dir(config.Path()), serviceChoiceName)
}

// serviceChosen takes a record it cannot look for as one that is there.
func serviceChosen() bool {
	_, err := os.Stat(serviceChoicePath())
	return !errors.Is(err, fs.ErrNotExist)
}

// recordServiceChoice notes that someone has turned the service on or off, so
// that nothing later decides for them.
func recordServiceChoice() error {
	path := serviceChoicePath()
	if err := os.MkdirAll(filepath.Dir(path), configDirMode); err != nil {
		return err
	}
	return os.WriteFile(path, nil, serviceChoiceMode)
}

func reportService(ctx context.Context, out io.Writer) {
	if !service.Supported {
		return
	}
	state, err := service.Query(ctx)
	switch {
	case err != nil:
		fmt.Fprintln(out, statusServiceNoManager)
		return
	case state.Masked:
		fmt.Fprintln(out, statusServiceMasked)
		return
	case state.Linked:
		fmt.Fprintln(out, statusServiceLinked)
		return
	case state.Owner == service.OwnerForeign || state.Loaded == service.OwnerForeign:
		fmt.Fprintln(out, statusServiceForeign)
		return
	case state.Owner == service.OwnerNone:
		fmt.Fprintln(out, statusServiceNone)
		return
	}
	enabled, runs := statusServiceOff, statusNo
	if state.Enabled {
		enabled = statusServiceOn
	}
	fmt.Fprintf(out, statusServiceFormat, enabled, state.Binary)
	if d, err := workbench.Look(); err == nil && d.Socket != "" {
		if d.Managed {
			runs = statusYes
		}
		fmt.Fprintf(out, statusServiceDaemon, runs)
	}
	if state.Moving() {
		fmt.Fprintln(out, statusServiceStarting)
	}
	if reason := state.Reason(); reason != "" && !state.Running() {
		fmt.Fprintf(out, statusServiceFailed, reason)
	}
}

func socketDirectoryFault(err error) *fault {
	var refused *workbench.SocketDirectoryError
	if errors.As(err, &refused) {
		return &fault{Problem: refused.Path + " " + refused.Problem, Fix: refused.Fix}
	}
	return faultOf(err, listTmpCommand)
}

func configFault(err error) *fault {
	return faultOf(err, editCommand+launch.ShellQuote(config.Path()))
}

func faultOf(err error, fix string) *fault {
	if err == nil {
		return nil
	}
	return &fault{Problem: err.Error(), Fix: fix}
}

// lingerFault matters only when a user manager would hold the daemon.
func lingerFault() *fault {
	if !userscope.Available() || userscope.Lingers() {
		return nil
	}
	return &fault{Problem: lingerProblem, Fix: userscope.EnableLingerCmd}
}

// loginPathFault asks a login shell as bare as the one ssh starts, since this
// terminal's own PATH would hide the fault.
func loginPathFault() *fault {
	shell := os.Getenv(shellEnvVar)
	if shell == "" {
		shell = fallbackShell
	}
	ctx, cancel := context.WithTimeout(context.Background(), loginShellWait)
	defer cancel()
	cmd := exec.CommandContext(ctx, shell, loginShellArgs...)
	cmd.Env = []string{pathEnvVar + "=" + systemPath, shellEnvVar + "=" + shell}
	for _, name := range loginEnvVars {
		if value, ok := os.LookupEnv(name); ok {
			cmd.Env = append(cmd.Env, name+"="+value)
		}
	}
	// A session of its own keeps the shell off this terminal, and lets the
	// timeout end whatever its startup files began.
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	cmd.Cancel = func() error { return syscall.Kill(-cmd.Process.Pid, syscall.SIGKILL) }
	err := cmd.Run()
	if ctx.Err() != nil {
		return &fault{Problem: fmt.Sprintf(loginShellSlowFormat, shell, loginShellWait), Fix: launch.ShellQuote(shell) + loginShellTry}
	}
	if err == nil {
		return nil
	}
	bin, _ := os.Executable()
	return &fault{Problem: fmt.Sprintf(loginPathFormat, shell), Fix: linkCommand + launch.ShellQuote(bin) + linkTarget}
}

func possessStop(c *cli.Context) error {
	if arg := c.Args().First(); arg != "" {
		return fmt.Errorf(unknownPossessFormat, errUnknownCommand, arg)
	}
	return workbench.WithLaunchLockContext(c.Context, func() error {
		note := ""
		cancelled, err := quietService(c.Context)
		if err != nil {
			return err
		}
		discovery, err := awaitClosing(c.Context)
		if err != nil {
			return errStopLegacy
		}
		if discovery.Socket == "" {
			// It may have crashed since quietService looked, and be on its way back.
			limited, cancel := context.WithTimeout(c.Context, serviceWait)
			defer cancel()
			state, err := service.Settle(limited, func(service.State) bool { return true })
			if err != nil {
				return errors.Join(unsettled(c.Context, err), workbench.MarkStopped())
			}
			if state.Up() {
				switch err := endService(c.Context); {
				case errors.Is(err, service.ErrForeign):
					note = serviceLeftNote
				case err != nil:
					return errors.Join(err, workbench.MarkStopped())
				case state.Loaded == service.OwnerQrouton:
					cancelled = true
				}
			}
			if err := workbench.MarkStopped(); err != nil {
				return err
			}
			if cancelled {
				fmt.Fprintln(c.App.Writer, serviceRestartCancelled)
			} else {
				fmt.Fprintln(c.App.Writer, nothingToStop)
			}
			if note != "" {
				fmt.Fprintln(c.App.Writer, note)
			}
			return nil
		}
		log := daemonLog(discovery.Socket)
		answer, err := workbench.Stop(c.Context, discovery.Socket, c.Bool(forceFlag))
		switch {
		case errors.Is(err, workbench.ErrWorkbenchUnreachable):
			// systemd is about to bring back one that crashed as it was asked.
			if !discovery.Managed || workbench.Answered(discovery.Socket) {
				return err
			}
		case err != nil:
			return errTooOldToStop
		case answer.Refused != "":
			return errStopBusy
		}
		// The control socket goes last, once every agent has.
		for deadline := time.Now().Add(stoppingWait); workbench.Answered(discovery.Socket) || workbench.Answered(discovery.GRPC); time.Sleep(closingInterval) {
			if time.Now().After(deadline) {
				return errors.Join(fmt.Errorf("%w: %s", errStillStopping, log), workbench.MarkStopped())
			}
		}
		if discovery.Managed {
			err := endService(c.Context)
			if errors.Is(err, service.ErrForeign) {
				note = serviceLeftNote
			} else if err != nil {
				return errors.Join(err, workbench.MarkStopped())
			}
		}
		// Last, since any daemon that published until now took it away.
		if err := workbench.MarkStopped(); err != nil {
			return err
		}
		fmt.Fprintln(c.App.Writer, stoppedText)
		if note != "" {
			fmt.Fprintln(c.App.Writer, note)
		}
		if answer.Windows != 0 {
			fmt.Fprintf(c.App.Writer, stoppedWindowsFormat, answer.Windows)
		}
		return nil
	})
}

// quietService waits out a start or stop that systemd has begun, and cancels a
// restart it has yet to begin.
func quietService(ctx context.Context) (cancelled bool, err error) {
	limited, cancel := context.WithTimeout(ctx, serviceWait)
	defer cancel()
	for {
		state, err := service.Settle(limited, func(s service.State) bool { return s.Ours() && s.Restarting() || serviceSettled(s) })
		if err != nil {
			return cancelled, unsettled(ctx, err)
		}
		if !state.Ours() || !state.Restarting() {
			return cancelled, nil
		}
		if err := service.Stop(limited); err != nil {
			return cancelled, unsettled(ctx, err)
		}
		cancelled = true
	}
}
