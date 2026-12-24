package main

import (
	"errors"
	"time"

	"github.com/kieranajp/qrouton/internal/launch"
)

const (
	appName  = "qrouton"
	appUsage = "assemble a multi-repo session and launch an agent runner in it"

	appDescription = "qrouton opens the workbench on the session you were last in, and on an\n" +
		"empty one when there are none. Sessions are assembled in the window."

	desktopFlag          = "desktop"
	desktopGPUI          = "gpui"
	desktopWails         = "wails"
	desktopFlagUsage     = "desktop to open (wails or gpui)"
	attachFlag           = "attach"
	attachFlagUsage      = "join a running workbench with --desktop gpui"
	gpuiEndpointFlag     = "gpui-endpoint"
	gpuiName             = "qrouton-gpui"
	gpuiSubject          = "the GPUI desktop"
	runnerFlag           = "runner"
	runnerFlagUsage      = "coding agent to launch (claude, codex, opencode or agy)"
	linearIssueFlag      = "linear-issue"
	linearIssueFlagUsage = "open a Linear issue in the New session flow"
	ticketFlag           = "ticket"
	ticketFlagUsage      = "open a Linear, Asana or GitHub ticket in the New session flow"
	linearPromptEnvVar   = "LINEAR_PROMPT"
	pathEnvVar           = "PATH"
	inspectEnvVar        = "QROUTON_INSPECT"

	possessName        = "possess"
	possessUsage       = "check this machine, then leave a daemon running on it with no window"
	possessDescription = "possess starts the daemon a window would, from this terminal's environment, and\n" +
		"returns. It checks the machine first and changes nothing if a check fails. With a\n" +
		"daemon already running, it refreshes that environment, and moves an idle one to\n" +
		"this build."
	possessStopName  = "stop"
	possessStopUsage = "stop the daemon, unless work is running"
	forceFlag        = "force"
	forceFlagUsage   = "stop even with work running, which ends every agent and tab"

	possessedFormat      = "qrouton is running on this machine — daemon log: %s\n"
	nothingToStop        = "no qrouton daemon is running"
	stoppedText          = "stopped the qrouton daemon"
	stoppedWindowsFormat = "windows still open: %d. Run qrouton or qrouton possess to start a new daemon, which they will follow\n"

	faultFormat          = logPrefix + " %s\n  fix: %s\n"
	lingerProblem        = "the daemon would stop when you log out, because linger is off"
	loginPathFormat      = "a login shell (%s) cannot find qrouton on its PATH"
	loginShellSlowFormat = "a login shell (%s) had not finished after %v"
	editCommand          = "${EDITOR:-vi} "
	listTmpCommand       = "ls -la /tmp"
	linkCommand          = "sudo ln -s "
	linkTarget           = " /usr/local/bin/" + appName

	shellEnvVar   = "SHELL"
	fallbackShell = "/bin/sh"
	systemPath    = "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"
	loginProbe    = "command -v " + appName
	loginShellTry = " -l -c '" + loginProbe + "'"

	// workbenchSpecFlag is the marker the detached workbench process is started
	// with. Hidden: it is qrouton talking to itself, and the spec behind it is
	// not something a user composes.
	workbenchSpecFlag = launch.WorkbenchSpecFlag

	logPrefix = appName + ":"

	// openedFormat is the whole of the successful result: the terminal is free
	// again, and the log is where to look if the window vanishes.
	openedFormat     = "opened %s — window log: %s, daemon log: %s\n"
	noSessionSubject = "an empty workbench"

	unscopedNotice = "systemd-run --user --scope is unavailable (it needs systemd 254 or later and a user manager), so sessions and tabs share the workbench's cgroup"

	macOSExecutablesDirName = "MacOS"
	macOSContentsDirName    = "Contents"
	macOSAppExtension       = ".app"
	homebrewBinDir          = "/opt/homebrew/bin"
	homebrewSbinDir         = "/opt/homebrew/sbin"
	localBinDir             = "/usr/local/bin"
	localSbinDir            = "/usr/local/sbin"
)

var bundledUserBinDirs = [][]string{
	{".local", "bin"},
	{".opencode", "bin"},
	{".bun", "bin"},
	{".cargo", "bin"},
	{".volta", "bin"},
	{".asdf", "shims"},
	{".mise", "shims"},
	{"Library", "pnpm"},
}

var (
	loginEnvVars   = []string{"HOME", "USER", "LOGNAME"}
	loginShellArgs = []string{"-l", "-c", loginProbe}
	loginShellWait = 20 * time.Second
)

var (
	errNoWindow       = errors.New("this build has no window; run qrouton possess to leave a daemon running here, and open it from the desktop app")
	errUnknownPossess = errors.New("qrouton possess has no such command")
	errNotPossessed   = errors.New("no daemon was started; run the commands above, then qrouton possess again")
	errStopBusy       = errors.New("work is still running, so the daemon was left alone; finish or unload it, or use --force to end it")
	errStopLegacy     = errors.New("what is running is a qrouton from before the daemon, or one that will not close; quit its window, then try again")
	errTooOldToStop   = errors.New("the running daemon is too old to be told to stop; run qrouton possess first, which replaces it when idle, then stop that one")
	errStillStopping  = errors.New("the daemon has not finished stopping; its log says why")

	errWorkbenchRunning   = errors.New(`a qrouton workbench is already open — use "+ New session" in it`)
	errNoSessionArguments = errors.New("qrouton takes no arguments; assemble a session in the window")
	errRunnerAtStart      = errors.New("--runner only applies when the workbench daemon starts, and one is already running; pick the runner in the New session form, or stop the daemon first")
	errLegacyWorkbench    = errors.New("the running qrouton workbench cannot open tickets; quit and restart it, then try again")
)

const (
	browserStartLogFormat  = "browser start: not serving: %v"
	restoreFailedLogFormat = "daemon: cannot publish its descriptor again: %v"
	pinFailedLogFormat     = "daemon: sessions will run the installed binary, whichever build that becomes: %v"

	olderBuildNotice      = "the workbench is still on an older build because it has work running; finish or unload it, then open qrouton again"
	unknownBuildNotice    = "the running workbench is too old to be refreshed; finish its work, stop it, then open qrouton again"
	rootPendingNotice     = "the new sessions root or thoughts folders apply once running sessions and tabs are finished or unloaded and qrouton is opened again"
	browserPortNotice     = "browserStart.port applies once the workbench daemon restarts"
	configUnappliedFormat = "config.json was not applied: %v"
	successorFailedFormat = "a fresh workbench daemon did not start, so the running one carries on: %v"
)
