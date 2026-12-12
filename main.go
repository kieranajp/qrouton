// qrouton — assemble a multi-repo session (worktrees off local mirrors) and launch an agent runner in it.
package main

import (
	"context"
	"fmt"
	"os"
	"path/filepath"

	agentcmd "github.com/kieranajp/qrouton/cmd/agent"
	agenteventcmd "github.com/kieranajp/qrouton/cmd/agentevent"
	mcpcmd "github.com/kieranajp/qrouton/cmd/mcp"
	modecmd "github.com/kieranajp/qrouton/cmd/mode"
	shellcmd "github.com/kieranajp/qrouton/cmd/shell"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/desktop"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/ticket"
	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/urfave/cli/v2"
)

// version is set by the package scripts via -X main.version=$version. A dev
// build leaves it empty, which turns --version and the update check off.
var version string

func main() {
	prepareEnvironment()
	app := &cli.App{
		Name:        appName,
		Usage:       appUsage,
		Description: appDescription,
		Version:     version,
		Flags: []cli.Flag{
			&cli.StringFlag{Name: runnerFlag, Usage: runnerFlagUsage},
			&cli.StringFlag{Name: linearIssueFlag, Usage: linearIssueFlagUsage},
			&cli.StringFlag{Name: ticketFlag, Usage: ticketFlagUsage},
			&cli.StringFlag{Name: workbenchSpecFlag, Hidden: true},
		},
		Commands: []*cli.Command{mcpcmd.Command, agenteventcmd.EventCommand, agenteventcmd.NoticeCommand, agentcmd.Command, modecmd.Command, shellcmd.Command},
		Action:   open,
	}
	if err := app.Run(os.Args); err != nil {
		fmt.Fprintln(os.Stderr, logPrefix, err)
		os.Exit(1)
	}
}

// open is the default action: the workbench, on the dashboard. Assembling a
// session is the window's own job.
func open(c *cli.Context) error {
	if spec := c.String(workbenchSpecFlag); spec != "" {
		return workbenchProcess(spec)
	}
	if arg := c.Args().First(); arg != "" {
		return fmt.Errorf("%w: %q", errNoSessionArguments, arg)
	}
	reference, prompt, err := offeredTicket(c)
	if err != nil {
		return err
	}
	return workbench.WithLaunchLock(func() error { return openLocked(c, reference, prompt) })
}

// offeredTicket is the ticket this invocation is opening on, canonical and ready
// to dedupe against. --linear-issue is the name Linear Desktop already holds in
// users' coding-tools.json, and it alone carries a free-text prompt.
func offeredTicket(c *cli.Context) (string, string, error) {
	flag, prompt := ticketFlag, ""
	switch {
	case c.IsSet(linearIssueFlag):
		flag, prompt = linearIssueFlag, os.Getenv(linearPromptEnvVar)
	case !c.IsSet(ticketFlag):
		return "", "", nil
	}
	canonical, err := ticket.Canonical(c.String(flag))
	if err != nil {
		return "", "", err
	}
	return canonical, prompt, nil
}

func openLocked(c *cli.Context, offered, prompt string) error {
	discovery := discoverProcess()
	if discovery.Legacy {
		if offered != "" {
			return errLegacyWorkbench
		}
		return errWorkbenchRunning
	}
	socket := discovery.Socket
	if socket != "" {
		windows := uint32(1)
		if discovery.GRPC != "" {
			var err error
			windows, err = daemonWindows(discovery.GRPC)
			if err != nil {
				return err
			}
		} else if offered == "" {
			return errWorkbenchRunning
		}
		if offered != "" {
			if _, err := workbench.OpenTicket(context.Background(), socket, offered, prompt); err != nil {
				return err
			}
			if windows != 0 {
				return nil
			}
		}
		return detachProcess(launch.WorkbenchSpec{Socket: socket}, os.Environ())
	}
	cfg, err := config.Load()
	if err != nil {
		return err
	}
	warnConfig(cfg)
	socket, err = workbench.NewSocketPath()
	if err != nil {
		return err
	}
	return detachProcess(launch.WorkbenchSpec{
		Daemon: true, Socket: socket, Runner: c.String(runnerFlag), Editor: editorFor(cfg),
		Ticket: offered, TicketPrompt: prompt,
	}, os.Environ())
}

var (
	detachProcess   = detach
	discoverProcess = workbench.Discover
)

func pickRunner(cfg *config.Config, id string) (launch.Runner, error) {
	if id != "" {
		return launch.ByID(cfg, id)
	}
	return launch.FirstInstalled(cfg)
}

// editorFor resolves the editor a session's windows open files with. Failing to
// is not fatal: qrouton renders the documents it can itself, so an unresolvable
// editor costs only the files it cannot, and must not keep the window shut.
func editorFor(cfg *config.Config) launch.EditorCommand {
	editor, _ := launch.ResolveEditor(cfg.Editor)
	return editor
}

// The daemon and each window have separate process groups and readiness checks.
func detach(spec launch.WorkbenchSpec, env []string) error {
	bin, err := os.Executable()
	if err != nil {
		return err
	}
	spec.Scoped = userscope.Available()
	if spec.Daemon {
		if err := launch.Detach(launch.WorkbenchArgv(bin, spec), env, spec.Socket, workbenchLog(spec)); err != nil {
			return err
		}
		spec.Daemon, spec.Ticket, spec.TicketPrompt = false, "", ""
	}
	log := workbenchLog(spec) + ".desktop"
	if err := launch.DetachDesktop(bin, spec, env, log); err != nil {
		return err
	}
	fmt.Fprintf(os.Stdout, openedFormat, subject(spec.SessionRoot), log)
	return nil
}

func workbenchProcess(marshalled string) error {
	spec, err := launch.ParseWorkbenchSpec(marshalled)
	if err != nil {
		return err
	}
	bin, err := os.Executable()
	if err != nil {
		return err
	}
	cfg, err := config.Load()
	if err != nil {
		return err
	}
	warnConfig(cfg)
	if userscope.Supported && !spec.Scoped {
		fmt.Fprintln(os.Stderr, logPrefix, unscopedNotice)
	}
	ports := workbenchPorts{cfg: cfg, bin: bin, spec: spec, env: os.Environ()}
	if spec.Daemon {
		return ports.daemon()
	}
	return desktop.Run(desktop.Options{
		Ready:        spec.WindowReady,
		Icon:         applicationIcon,
		Version:      version,
		SessionRoot:  spec.SessionRoot,
		Resume:       spec.Resume,
		Socket:       spec.Socket,
		Inspect:      os.Getenv(inspectEnvVar) == "1",
		Ticket:       spec.Ticket,
		TicketPrompt: spec.TicketPrompt,
		Config:       cfg,
		Launcher:     ports,
		Relauncher:   ports,
	})
}

// workbenchPorts is launch, as the workbench reaches it. desktop names the ports
// and this answers them, so the package linked against a webview never links
// launch.
type workbenchPorts struct {
	cfg  *config.Config
	bin  string
	spec launch.WorkbenchSpec
	env  []string
}

// Agent builds a session's supervisor command when the workbench boots it, so
// the socket it is served on and the manifest it reads are the current ones. A
// session assembled in the overlay names its own agent; anything else takes the
// workbench's.
func (p workbenchPorts) Agent(req core.AgentRequest) (core.AgentCommand, error) {
	id := req.RunnerID
	if id == "" {
		id = p.spec.Runner
	}
	cfg := p.cfg.Snapshot()
	runner, err := pickRunner(cfg, id)
	if err != nil {
		return core.AgentCommand{}, err
	}
	runner, err = launch.WithProfile(cfg, runner, req.ProfileID)
	if err != nil {
		return core.AgentCommand{}, err
	}
	argv, env, err := launch.Launch(req.SessionRoot, runner, p.bin, req.Socket, editorFor(cfg), req.Resume)
	if err != nil {
		return core.AgentCommand{}, err
	}
	return core.AgentCommand{Argv: argv, Env: env, RunnerID: runner.ID, ProfileID: runner.Profile.ID}, nil
}

// Shell and Reveal are built per session, because the landing-list path does not
// know which one the workbench settles on when it opens.
func (p workbenchPorts) Shell(sessionRoot string) []string {
	return launch.ShellArgv(p.bin, sessionRoot)
}

func (p workbenchPorts) Reveal(sessionRoot string) []string { return launch.RevealArgv(sessionRoot) }

func (p workbenchPorts) OpenText(path string) []string { return launch.OpenTextArgv(path) }

func (p workbenchPorts) CopyImage(path string) []string { return launch.CopyImageArgv(path) }

func (p workbenchPorts) CopyFile(path string) []string { return launch.CopyFileArgv(path) }

// Document reaches the same decision the agent's file tool does.
func (p workbenchPorts) Document(sessionRoot, name string) (workbench.WindowOptions, error) {
	return launch.DocumentWindow(sessionRoot, name, editorFor(p.cfg.Snapshot()), workbench.LineSpan{})
}

// Runners lists each runner's default account, then its named profiles in
// config order.
func (p workbenchPorts) Runners() ([]assembly.Runner, error) {
	cfg := p.cfg.Snapshot()
	runners, err := launch.Runners(cfg)
	if err != nil {
		return nil, err
	}
	out := make([]assembly.Runner, 0, len(runners))
	for _, r := range runners {
		out = append(out, assembly.Runner{ID: r.ID, Label: r.Label, Installed: r.Path != ""})
	}
	return assembly.WithProfiles(out, cfg.Profiles), nil
}

func (p workbenchPorts) Signal(sessionRoot string) { launch.SignalSupervisor(sessionRoot) }

func (p workbenchPorts) SignInCommand(runnerID string, profile config.RunnerProfile) ([]string, error) {
	runner, err := launch.ByID(p.cfg.Snapshot(), runnerID)
	if err != nil {
		return nil, err
	}
	runner.Profile = profile
	return launch.SignInCommand(runner)
}

func (p workbenchPorts) ProbeSignIn(ctx context.Context, runnerID string, profile config.RunnerProfile) launch.SignIn {
	runner, err := launch.ByID(p.cfg.Snapshot(), runnerID)
	if err != nil {
		return launch.SignIn{State: launch.SignInUnknown}
	}
	runner.Profile = profile
	return launch.ProbeSignIn(ctx, runner)
}

func (p workbenchPorts) ValidateEditor(argv []string) error {
	if len(argv) == 0 {
		return nil
	}
	_, err := launch.ResolveEditor(argv)
	return err
}

func (p workbenchPorts) ValidateLaunch(overrides map[string][]string) error {
	_, err := launch.Runners(&config.Config{Launch: overrides})
	return err
}

// Relaunch runs in the requesting desktop after the host has applied settings.
func (p workbenchPorts) Relaunch(_ func() (string, string)) error {
	return workbench.WithLaunchLock(func() error {
		d := workbench.Discover()
		if d.GRPC == "" {
			return workbench.ErrWorkbenchUnreachable
		}
		if _, err := daemonWindows(d.GRPC); err != nil {
			return err
		}
		next := launch.WorkbenchSpec{Socket: d.Socket, Scoped: p.spec.Scoped}
		return launch.DetachDesktop(p.bin, next, config.WithoutOverrides(p.env), workbenchLog(next)+".desktop")
	})
}

// workbenchLog is where the detached process's stdio lands: inside the session
// when there is one, and beside its control socket on the landing-list path,
// which has not chosen a session yet.
func workbenchLog(spec launch.WorkbenchSpec) string {
	if spec.SessionRoot == "" {
		return workbench.ProcessLog(spec.Socket)
	}
	return sessionpaths.WorkbenchLog(spec.SessionRoot)
}

func subject(sessionRoot string) string {
	if sessionRoot == "" {
		return noSessionSubject
	}
	return filepath.Base(sessionRoot)
}

func warnConfig(cfg *config.Config) {
	for _, w := range cfg.Warnings() {
		fmt.Fprintln(os.Stderr, logPrefix, w)
	}
}
