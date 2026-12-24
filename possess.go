package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"runtime"
	"time"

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

// possessChecks all run before a daemon is contacted, since that sends it this
// environment.
var possessChecks = []func() *fault{socketDirectoryFault, configFault, lingerFault, loginPathFault}

func possess(c *cli.Context) error {
	if arg := c.Args().First(); arg != "" {
		return fmt.Errorf("%w: %q", errUnknownPossess, arg)
	}
	failed := false
	for _, check := range possessChecks {
		if found := check(); found != nil {
			failed = true
			fmt.Fprintf(os.Stderr, faultFormat, found.Problem, found.Fix)
		}
	}
	if failed {
		return errNotPossessed
	}
	return workbench.WithLaunchLock(func() error { return possessLocked(c) })
}

func possessLocked(c *cli.Context) error {
	// Someone ran this for its environment, whether or not ssh gave them a terminal.
	discovery, _, err := takeRunning(c.String(runnerFlag), false, true)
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
	spec, err := freshDaemon(c.String(runnerFlag))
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

func socketDirectoryFault() *fault {
	_, err := workbench.SocketDirectory()
	var refused *workbench.SocketDirectoryError
	if errors.As(err, &refused) {
		return &fault{Problem: refused.Path + " " + refused.Problem, Fix: refused.Fix}
	}
	if runtime.GOOS == windowsOS {
		return faultOf(err, listLocalCommand)
	}
	return faultOf(err, listTmpCommand)
}

func configFault() *fault {
	_, err := config.Load()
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
		return fmt.Errorf("%w: %q", errUnknownPossess, arg)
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
