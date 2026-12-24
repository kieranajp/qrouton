package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"runtime"
	"slices"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/hostos"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/urfave/cli/v2"
)

var possessCommand = &cli.Command{
	Name:        possessName,
	Usage:       possessUsage,
	Description: possessDescription,
	Action:      possess,
	Subcommands: []*cli.Command{{
		Name:        possessStatusName,
		Usage:       possessStatusUsage,
		Description: possessStatusDescription,
		Action:      possessStatus,
	}, {
		Name:   possessStopName,
		Usage:  possessStopUsage,
		Flags:  []cli.Flag{&cli.BoolFlag{Name: forceFlag, Usage: forceFlagUsage}},
		Action: possessStop,
	}},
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
	found := []*fault{socketDirectoryFault(directory), configFault(settings), lingerFault(), loginPathFault()}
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
	return workbench.WithLaunchLock(func() error { return possessLocked(c) })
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
	err := reportDaemon(c.Context, c.App.Writer)
	found := faults(workbench.CheckSocketDirectory(), config.Check())
	report(c.App.Writer, found)
	if len(found) == 0 {
		fmt.Fprintln(c.App.Writer, checksPassed)
	}
	return err
}

// reportDaemon returns an error when no daemon is running.
func reportDaemon(ctx context.Context, out io.Writer) error {
	discovery, err := workbench.Look()
	switch {
	case err != nil:
		fmt.Fprintln(out, daemonUnreadable)
		return errNoDaemon
	case discovery.Legacy:
		fmt.Fprintln(out, daemonLegacy)
		return errNoDaemon
	case discovery.Socket == "":
		fmt.Fprintln(out, daemonAbsent)
		return errNoDaemon
	}
	fmt.Fprintln(out, daemonRunning)
	status, err := workbench.Status(ctx, discovery.Socket)
	work := workIdle
	if status.Working {
		work = workRunning
	}
	if err != nil {
		// A daemon from before the status operation still says this much.
		hello, err := daemonHello(discovery.GRPC)
		if err != nil {
			fmt.Fprintf(out, daemonSilentFormat, err)
			return nil
		}
		status.Build, status.Windows, work = hello.GetBuild(), hello.GetWindowCount(), workUnknown
	}
	if own := api.Build(version); status.Build == own {
		fmt.Fprintf(out, sameBuildFormat, own)
	} else {
		fmt.Fprintf(out, otherBuildFormat, status.Build, own)
	}
	fmt.Fprintf(out, windowsAndWorkFormat, status.Windows, work)
	return nil
}

func possessLocked(c *cli.Context) error {
	// Someone ran this for its environment, whether or not ssh gave them a terminal.
	discovery, _, err := takeRunning(false, true)
	if err != nil {
		return err
	}
	if discovery.Socket != "" {
		if discovery.GRPC == "" {
			return errWorkbenchRunning
		}
		if _, err := daemonWindows(discovery.GRPC); err != nil {
			return err
		}
		fmt.Fprintf(c.App.Writer, possessedFormat, workbench.ProcessLog(discovery.Socket))
		return nil
	}
	bin, err := os.Executable()
	if err != nil {
		return err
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
	return nil
}

func socketDirectoryFault(err error) *fault {
	var refused *workbench.SocketDirectoryError
	if errors.As(err, &refused) {
		return &fault{Problem: refused.Path + " " + refused.Problem, Fix: refused.Fix}
	}
	if runtime.GOOS == windowsOS {
		return faultOf(err, listLocalCommand)
	}
	return faultOf(err, listTmpCommand)
}

func configFault(err error) *fault {
	if runtime.GOOS == windowsOS {
		return faultOf(err, fmt.Sprintf(notepadFormat, config.Path()))
	}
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
// terminal's own PATH would hide the fault. Windows has no login shell to ask.
func loginPathFault() *fault {
	if runtime.GOOS == windowsOS {
		return nil
	}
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
	hostos.NewSession(cmd)
	cmd.Cancel = func() error { return hostos.KillTree(cmd.Process.Pid) }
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
	return workbench.WithLaunchLock(func() error {
		discovery, err := awaitClosing(c.Context)
		if err != nil {
			return errStopLegacy
		}
		if discovery.Socket == "" {
			if err := workbench.MarkStopped(); err != nil {
				return err
			}
			fmt.Fprintln(c.App.Writer, nothingToStop)
			return nil
		}
		answer, err := workbench.Stop(c.Context, discovery.Socket, c.Bool(forceFlag))
		switch {
		case errors.Is(err, workbench.ErrWorkbenchUnreachable):
			return err
		case err != nil:
			return errTooOldToStop
		case answer.Refused != "":
			return errStopBusy
		}
		if err := workbench.MarkStopped(); err != nil {
			return err
		}
		// The control socket goes last, once every agent has.
		for deadline := time.Now().Add(stoppingWait); workbench.Answered(discovery.Socket) || workbench.Answered(discovery.GRPC); time.Sleep(closingInterval) {
			if time.Now().After(deadline) {
				return fmt.Errorf("%w: %s", errStillStopping, workbench.ProcessLog(discovery.Socket))
			}
		}
		fmt.Fprintln(c.App.Writer, stoppedText)
		if answer.Windows != 0 {
			fmt.Fprintf(c.App.Writer, stoppedWindowsFormat, answer.Windows)
		}
		return nil
	})
}
