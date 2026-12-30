// qrouton — assemble a multi-repo session (worktrees off local mirrors) and launch an agent runner in it.
package main

import (
	"bytes"
	"cmp"
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"syscall"
	"time"

	agentcmd "github.com/kieranajp/qrouton/cmd/agent"
	agenteventcmd "github.com/kieranajp/qrouton/cmd/agentevent"
	environmentcmd "github.com/kieranajp/qrouton/cmd/environment"
	hostscmd "github.com/kieranajp/qrouton/cmd/hosts"
	mcpcmd "github.com/kieranajp/qrouton/cmd/mcp"
	relaycmd "github.com/kieranajp/qrouton/cmd/relay"
	shellcmd "github.com/kieranajp/qrouton/cmd/shell"
	"github.com/kieranajp/qrouton/internal/api"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/remote"
	"github.com/kieranajp/qrouton/internal/service"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/ticket"
	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/mattn/go-isatty"
	"github.com/urfave/cli/v2"
)

// version is set by the package scripts via -X main.version. A build that is
// not a release leaves it empty, which turns the update check off.
var version string

// defaultDesktop is the one to open when nobody names one.
var defaultDesktop = desktopWails

func main() {
	if asker := os.Getenv(remote.AskpassEnvVar); asker != "" {
		os.Exit(remote.Askpass(asker, os.Args[1:]))
	}
	prepareEnvironment()
	if err := commandLine().Run(os.Args); err != nil {
		fmt.Fprintln(os.Stderr, logPrefix, err)
		os.Exit(exitCode(err))
	}
}

func exitCode(err error) int {
	var coded *exitError
	if errors.As(err, &coded) {
		return coded.code
	}
	return 1
}

func commandLine() *cli.App {
	revision, modified := api.Revision()
	app := &cli.App{
		Name:        appName,
		Usage:       appUsage,
		Description: appDescription,
		Version:     versionText(version, revision, modified),
		Flags: []cli.Flag{
			&cli.StringFlag{Name: linearIssueFlag, Hidden: true},
			&cli.StringFlag{Name: ticketFlag, Usage: ticketFlagUsage, Hidden: !hasWindow},
			&cli.StringFlag{Name: workbenchSpecFlag, Hidden: true},
		},
		Commands: []*cli.Command{possessCommand, connectCommand, internalCommand},
		Action:   open,
	}
	configureDesktop(app)
	return app
}

// internalCommand holds the commands qrouton starts itself with.
var internalCommand = &cli.Command{
	Name:        launch.InternalCommand,
	Usage:       internalUsage,
	Description: internalDescription,
	Hidden:      true,
	Subcommands: append([]*cli.Command{agentcmd.Command, mcpcmd.Command, agenteventcmd.EventCommand, agenteventcmd.NoticeCommand, shellcmd.Command, relaycmd.Command, linkProcessCommand, hostscmd.Command},
		onlyWithService(daemonCommand, environmentcmd.Command)...),
}

func onlyWithService(commands ...*cli.Command) []*cli.Command {
	if !service.Supported {
		return nil
	}
	return commands
}

// versionText names the release, if this is one, and the commit it was built from.
func versionText(version, revision string, modified bool) string {
	if revision == "" {
		return strings.TrimSpace(version + " " + noRevision)
	}
	revision = revision[:min(len(revision), shortRevision)]
	if modified {
		revision += modifiedMark
	}
	return strings.TrimSpace(version + " " + revision)
}

// open is the default action: the workbench, on the dashboard. Assembling a
// session is the window's own job.
func open(c *cli.Context) error {
	if spec := c.String(workbenchSpecFlag); spec != "" {
		return workbenchProcess(spec)
	}
	if arg := c.Args().First(); slices.ContainsFunc(possessCommand.Subcommands, func(sub *cli.Command) bool { return sub.Name == arg }) {
		return fmt.Errorf(misplacedPossessFormat, errUnknownCommand, arg, arg)
	} else if arg != "" {
		return fmt.Errorf(unknownCommandFormat, errUnknownCommand, arg)
	}
	return openDesktop(c)
}

type startDesktop func(launch.WorkbenchSpec, []string) error

func launchDesktop(c *cli.Context, start startDesktop) error {
	reference, prompt, err := offeredTicket(c)
	if err != nil {
		return err
	}
	err = withService(c.Context, func(state service.State) error { return openLocked(c.Context, state, reference, prompt, start) })
	return launchError(err)
}

func launchError(err error) error {
	var path *os.PathError
	if !errors.As(err, &path) {
		return err
	}
	dir := filepath.Dir(path.Path)
	if path.Op == "mkdir" {
		dir = path.Path
	}
	switch {
	case errors.Is(path, syscall.EDQUOT):
		return &storageError{fmt.Sprintf(launchQuotaFormat, dir), err}
	case errors.Is(path, syscall.ENOSPC):
		return &storageError{fmt.Sprintf(launchFullFormat, dir), err}
	default:
		return err
	}
}

// offeredTicket is the ticket this invocation is opening on, canonical and ready
// to dedupe against. --linear-issue is the name Linear Desktop already holds in
// users' coding-tools.json, and it alone carries a free-text prompt.
func offeredTicket(c *cli.Context) (string, string, error) {
	flag, prompt := ticketFlag, ""
	switch {
	case c.IsSet(linearIssueFlag) && c.IsSet(ticketFlag):
		return "", "", errTwoTickets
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

func openLocked(ctx context.Context, state service.State, offered, prompt string, start startDesktop) error {
	discovery, answer, err := takeRunning(ctx, presence{ticket: offered != "", interactive: fromTerminal(), waits: state.Manager})
	if err != nil {
		return err
	}
	socket := discovery.Socket
	if socket != "" {
		windows := uint32(1)
		if discovery.GRPC != "" {
			var err error
			windows, err = reachable(discovery)
			if err != nil {
				return err
			}
			// The old daemon's windows are on their way to the new one.
			if answer.Replaced {
				windows = max(windows, answer.Windows)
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
		return start(launch.WorkbenchSpec{Socket: socket, Runner: answer.Runner, Notices: answer.Notes}, os.Environ())
	}
	spec, err := freshDaemon()
	if err != nil {
		return err
	}
	spec.Ticket, spec.TicketPrompt = offered, prompt
	return start(spec, os.Environ())
}

// presence is how a launch presents itself to the running daemon.
type presence struct {
	ticket, interactive bool
	// waits says systemd answers this launcher, and move that its service would
	// run the daemon this launch wants.
	waits, move bool
}

// takeRunning presents this launch to the daemon already running, if there is
// one, and finds whichever serves afterwards.
func takeRunning(ctx context.Context, p presence) (workbench.Discovery, workbench.LaunchAnswer, error) {
	discovery := discoverProcess()
	if discovery.Legacy {
		if p.ticket {
			return discovery, workbench.LaunchAnswer{}, errLegacyWorkbench
		}
		return discovery, workbench.LaunchAnswer{}, errWorkbenchRunning
	}
	if discovery.GRPC == "" {
		return discovery, workbench.LaunchAnswer{}, nil
	}
	answer, err := presentLaunch(discovery.Socket, p)
	if err != nil {
		return discovery, answer, err
	}
	switch {
	case answer.Replaced && answer.Managed:
		if discovery, err = startService(ctx, discovery.Socket); err != nil {
			return discovery, answer, err
		}
		// The new daemon has only systemd's environment until a launch brings one.
		// Not waiting stops an install under way from asking for yet another.
		p.waits = false
		again, err := presentLaunch(discovery.Socket, p)
		if err != nil {
			return discovery, answer, err
		}
		answer.Notes = append(answer.Notes, again.Notes...)
	case answer.Replaced:
		discovery = discoverProcess()
	}
	reportLaunchNotes(os.Stderr, answer.Notes)
	return discovery, answer, nil
}

func reportLaunchNotes(out io.Writer, notes []string) {
	for i, note := range notes {
		if note == legacyOlderBuildNotice {
			notes[i] = olderBuildNotice
		}
		fmt.Fprintln(out, logPrefix, notes[i])
	}
}

// freshDaemon is a daemon to start where none is running.
func freshDaemon() (launch.WorkbenchSpec, error) {
	cfg, err := config.Load()
	if err != nil {
		return launch.WorkbenchSpec{}, err
	}
	warnConfig(cfg)
	socket, err := workbench.NewSocketPath()
	return launch.WorkbenchSpec{Daemon: true, Socket: socket, Editor: editorFor(cfg)}, err
}

var (
	detachProcess   = detach
	discoverProcess = workbench.Discover
)

// presentLaunch tells the running daemon about this launch. One from before
// launches were presented can only be attached to as it is.
func presentLaunch(socket string, p presence) (workbench.LaunchAnswer, error) {
	bin, err := os.Executable()
	if err != nil {
		return workbench.LaunchAnswer{}, err
	}
	answer, err := workbench.Launch(context.Background(), socket, workbench.LaunchRequest{
		Build: api.Build(version), Protocol: api.ProtocolVersion, Bin: bin, Env: os.Environ(), Interactive: p.interactive, Ticket: p.ticket,
		Waits: p.waits, Move: p.move,
	})
	switch {
	case errors.Is(err, workbench.ErrWorkbenchUnreachable):
		return answer, err
	case err != nil:
		return workbench.LaunchAnswer{Notes: []string{unknownBuildNotice}}, nil
	}
	return answer, nil
}

// fromTerminal tells a user's launch from one another program made.
func fromTerminal() bool {
	return slices.ContainsFunc([]*os.File{os.Stdin, os.Stdout, os.Stderr}, func(f *os.File) bool { return isatty.IsTerminal(f.Fd()) })
}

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
	return detachWith(spec, env, openWindow)
}

func detachWith(spec launch.WorkbenchSpec, env []string, window func(string, launch.WorkbenchSpec, []string) error) error {
	display, found := findDisplay()
	if !found {
		return errNoDisplay
	}
	bin, err := os.Executable()
	if err != nil {
		return err
	}
	spec.Scoped, spec.Interactive = userscope.Available(), fromTerminal()
	if spec.Interactive {
		spec.Notices = nil
	}
	if spec.Daemon {
		if err := startDaemon(bin, spec, env); err != nil {
			return err
		}
		spec.Daemon, spec.Ticket, spec.TicketPrompt = false, "", ""
	}
	return window(bin, spec, append(slices.Clip(env), display...))
}

const (
	waylandVar     = "WAYLAND_DISPLAY"
	defaultWayland = "wayland-0"
	// displayWait bounds a desktop that listens but never answers.
	displayWait = time.Second
)

// findDisplay reports whether a window could open, and what to add to its
// environment. GTK tries wayland-0 when nothing names a display and GPUI does not,
// so a desktop answering there is named for both.
func findDisplay() (env []string, found bool) {
	if runtime.GOOS != "linux" || os.Getenv(waylandVar) != "" || os.Getenv("DISPLAY") != "" {
		return nil, true
	}
	dir := os.Getenv("XDG_RUNTIME_DIR")
	if dir == "" {
		return nil, false
	}
	desktop, err := net.DialTimeout("unix", filepath.Join(dir, defaultWayland), displayWait)
	if err != nil {
		return nil, false
	}
	desktop.Close()
	return []string{waylandVar + "=" + defaultWayland}, true
}

func startDaemon(bin string, spec launch.WorkbenchSpec, env []string) error {
	return startDetached(context.Background(), bin, spec, env)
}

func openWindow(bin string, spec launch.WorkbenchSpec, env []string) error {
	log := workbench.WindowLog(spec.Socket)
	if err := launch.DetachDesktop(context.Background(), bin, spec, env, log); err != nil {
		return err
	}
	fmt.Fprintf(os.Stdout, openedFormat, subject(spec.SessionRoot), log, daemonLog(spec.Socket))
	return nil
}

func workbenchProcess(marshalled string) error {
	spec, err := launch.ParseWorkbenchSpec(marshalled)
	if err != nil {
		return err
	}
	err = runWorkbench(spec)
	if err != nil && spec.Host != "" {
		_ = spec.WindowFailed(err)
	}
	return err
}

func runWorkbench(spec launch.WorkbenchSpec) error {
	bin, err := os.Executable()
	if err != nil {
		return err
	}
	cfg, err := config.Load()
	if err != nil {
		return err
	}
	warnConfig(cfg)
	warnUnscoped(spec)
	ports := workbenchPorts{cfg: cfg, bin: bin, spec: spec, env: os.Environ()}
	if spec.Daemon {
		return ports.daemon()
	}
	return ports.window()
}

func warnUnscoped(spec launch.WorkbenchSpec) {
	if userscope.Supported && !spec.Scoped {
		fmt.Fprintln(os.Stderr, logPrefix, unscopedNotice)
	}
}

// workbenchPorts is launch, as the workbench reaches it. desktop names the ports
// and this answers them, so the package linked against a webview never links
// launch.
type workbenchPorts struct {
	cfg *config.Config
	bin string
	// child is the copy of this build that sessions run, or empty for bin.
	child string
	spec  launch.WorkbenchSpec
	env   []string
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
	argv, env, err := launch.Launch(req.SessionRoot, runner, p.childBin(), req.Socket, editorFor(cfg), req.Resume)
	if err != nil {
		return core.AgentCommand{}, err
	}
	return core.AgentCommand{Argv: argv, Env: env, RunnerID: runner.ID, ProfileID: runner.Profile.ID}, nil
}

// Shell and Reveal are built per session, because the landing-list path does not
// know which one the workbench settles on when it opens.
func (p workbenchPorts) Shell(sessionRoot string) []string {
	return launch.ShellArgv(p.childBin(), sessionRoot)
}

func (p workbenchPorts) childBin() string { return cmp.Or(p.child, p.bin) }

func (p workbenchPorts) Reveal(sessionRoot string) []string { return launch.RevealArgv(sessionRoot) }

func (p workbenchPorts) OpenText(path string) []string { return launch.OpenTextArgv(path) }

func (p workbenchPorts) CopyImage(path string) []string { return launch.CopyImageArgv(path) }

func (p workbenchPorts) CopyFile(path string) []string { return launch.CopyFileArgv(path) }

func (p workbenchPorts) Chime() []string { return launch.ChimeArgv() }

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
		next := launch.WorkbenchSpec{Socket: d.Socket, Runner: p.spec.Runner, Scoped: p.spec.Scoped, Interactive: p.spec.Interactive}
		return launch.DetachDesktop(context.Background(), p.bin, next, config.WithoutOverrides(p.env), workbench.WindowLog(d.Socket))
	})
}

// Open opens a window on host, or on this machine when host is empty, and
// returns once it is up. asker takes ssh's questions. No lock is held here.
func (p workbenchPorts) Open(ctx context.Context, host, asker string) error {
	if host == "" {
		return p.openHere(ctx)
	}
	socket, err := workbench.NewSocketPath()
	if err != nil {
		return err
	}
	spec := launch.WorkbenchSpec{Host: host, Asker: asker, Socket: socket, Scoped: p.spec.Scoped}
	return launch.DetachDesktop(ctx, p.bin, spec, p.env, workbench.WindowLog(socket))
}

// openHere is a launch as a menu would make it, which waits for its window.
func (p workbenchPorts) openHere(ctx context.Context) error {
	var said bytes.Buffer
	cmd := exec.CommandContext(ctx, p.bin, "--"+desktopFlag, desktopWails)
	cmd.Env, cmd.Stderr = p.env, &said
	err := cmd.Run()
	if text := strings.TrimSpace(said.String()); err != nil && text != "" && ctx.Err() == nil {
		return errors.New(text)
	}
	return cmp.Or(ctx.Err(), err)
}

// Find names the control socket of a daemon that is already serving.
func (p workbenchPorts) Find() (string, bool) {
	d := discoverProcess()
	return d.Socket, d.GRPC != ""
}

// Revive is the launcher's own path for a window whose daemon has gone: it
// takes the daemon that is running, or starts one. systemd brings back its own
// daemon, so a window waits for that, and never undoes a stop or a failure.
func (p workbenchPorts) Revive(ctx context.Context) (string, error) {
	var socket string
	err := withService(ctx, func(state service.State) error {
		d, err := awaitClosing(ctx)
		if err != nil {
			return err
		}
		if d.GRPC != "" {
			socket = d.Socket
			_, err := daemonWindows(d.GRPC)
			return err
		}
		if state.Ours() && state.Failed() {
			return serviceFailure(state, nil)
		}
		if workbench.MarkedStopped() || state.Ours() && state.Cancelled() {
			return api.ErrWorkbenchStopped
		}
		if socket, err = workbench.NewSocketPath(); err != nil {
			return err
		}
		next := launch.WorkbenchSpec{Daemon: true, Socket: socket, Runner: p.spec.Runner, Scoped: p.spec.Scoped, Interactive: p.spec.Interactive}
		return startDetached(ctx, p.bin, next, p.env)
	})
	return socket, err
}

// awaitClosing gives a daemon on its way out time to go, since one that still
// answers its control socket alone is neither usable nor safe to replace.
func awaitClosing(ctx context.Context) (workbench.Discovery, error) {
	for deadline := time.Now().Add(closingWait); ; {
		d := discoverProcess()
		if d.GRPC != "" || (d.Socket == "" && !d.Legacy) {
			return d, nil
		}
		if time.Now().After(deadline) {
			return d, errWorkbenchRunning
		}
		select {
		case <-ctx.Done():
			return d, ctx.Err()
		case <-time.After(closingInterval):
		}
	}
}

// workbenchLog is where the detached process's stdio lands: inside the session
// when there is one, and beside its control socket on the landing-list path,
// which has not chosen a session yet. A session whose private folder leads
// elsewhere cannot launch, so its log goes beside the socket too.
func workbenchLog(spec launch.WorkbenchSpec) string {
	if spec.SessionRoot == "" || sessionpaths.CheckPrivate(spec.SessionRoot) != nil {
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
