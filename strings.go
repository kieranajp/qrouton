package main

import (
	"errors"
	"time"

	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/service"
)

const (
	appName  = "qrouton"
	appUsage = "assemble a multi-repo session and run a coding agent in it"

	desktopFlag      = "desktop"
	desktopGPUI      = "gpui"
	desktopWails     = "wails"
	desktopFlagUsage = "desktop to open, gpui or wails"
	gpuiEndpointFlag = "gpui-endpoint"
	gpuiReviveFlag   = "gpui-revive"
	hostFlag         = "host"
	sessionFlag      = "session"
	noticeFlag       = "notice"
	gpuiName         = "qrouton-gpui"
	gpuiSubject      = "the GPUI desktop"

	// linearIssueFlag is hidden, but Linear's config on users' machines calls it.
	linearIssueFlag    = "linear-issue"
	ticketFlag         = "ticket"
	ticketFlagUsage    = "open a Linear, Asana or GitHub ticket as a new session"
	linearPromptEnvVar = "LINEAR_PROMPT"
	pathEnvVar         = "PATH"
	inspectEnvVar      = "QROUTON_INSPECT"

	possessName        = "possess"
	possessUsage       = "check this machine, then leave a daemon running on it with no window"
	possessDescription = "possess starts the daemon a window would, from this terminal's environment, and\n" +
		"returns. It checks the machine first and starts nothing if a check fails. With a\n" +
		"daemon already running, it refreshes that environment, and moves an idle one to\n" +
		"this build. The first time a release does this on Linux, it also has systemd start\n" +
		"the daemon from then on, which qrouton possess disable undoes."
	possessStatusName        = "status"
	possessStatusUsage       = "show the daemon and check this machine, changing nothing"
	possessStatusDescription = "status exits with 0 when a daemon is running and 1 when none is. A failed check\n" +
		"does not change that. It cannot tell whether the sessions folder could be made."
	statusJSONUsage  = "print only what is known of the daemon, as JSON"
	possessStopName  = "stop"
	possessStopUsage = "stop the daemon, unless work is running"
	forceFlag        = "force"
	forceFlagUsage   = "stop even with work running, which ends every agent and tab"

	possessRestartName        = "restart"
	possessRestartUsage       = "move the daemon to the installed build, reopening its sessions"
	possessRestartDescription = "restart does nothing if the daemon already runs the build that is installed, and\n" +
		"stops nothing until the new build has started. Agents come back at their prompt with\n" +
		"their conversations. What they were doing ends, and so does everything in the tabs."
	restartForceUsage = "restart even with work running"
	restartJSONUsage  = "print only the result, as JSON"

	possessEnableName        = "enable"
	possessEnableUsage       = "have systemd start the daemon at login and after a crash"
	possessEnableDescription = "enable has the systemd user service run this qrouton, then does as possess does. An\n" +
		"idle daemon moves to the service at once, and a busy one at a later possess."
	possessDisableName  = "disable"
	possessDisableUsage = "stop systemd starting the daemon, leaving the current one running"

	possessedFormat       = "qrouton is running on this machine — daemon log: %s\n"
	daemonRunning         = "daemon: running"
	daemonAbsent          = "daemon: not running; qrouton possess starts one"
	daemonLegacy          = "daemon: not running, but a qrouton from before the daemon is, or one that is closing"
	daemonUnreadable      = "daemon: unknown, because its socket directory is not safe to use"
	daemonSilentFormat    = "it is too old, or too new, to say more: %s\n"
	daemonStateRunning    = "running"
	daemonStateAbsent     = "absent"
	daemonStateLegacy     = "legacy"
	daemonStateUnreadable = "unreadable"
	sameBuildFormat       = "build: %s, the same as this qrouton\n"
	otherBuildFormat      = "build: %s, but this qrouton is %s\n"
	windowsAndWorkFormat  = "open windows: %d\nwork in progress: %s\n"
	installedFormat       = "installed build: %s, which takes over the next time qrouton opens with no work in progress\n"
	installedUnfitFormat  = "installed build: %s, which cannot start: %s\n"
	installedUnnamed      = "unknown"
	workRunning           = "yes"
	workIdle              = "no"
	workUnknown           = "unknown, because the daemon is too old to say"
	checksPassed          = "checks: no problems found"

	connectName        = "connect"
	connectUsage       = "keep a connection to the daemon on another machine, over ssh"
	connectArgs        = "<host>"
	connectDescription = "connect signs in with ssh, prints the path of a local socket that reaches the\n" +
		"daemon on the host, and stays until you interrupt it. It never starts a daemon:\n" +
		"run qrouton possess on the host first.\n\n" +
		"It exits with 0 when interrupted, 3 when ssh refused the sign-in or the host\n" +
		"key, 4 when the host has no daemon running or no qrouton, 5 when the two\n" +
		"versions cannot talk, 6 when ssh could not reach the host, and 1 otherwise."
	connectCheckUsage = "sign in, print the host and its version, and exit"
	jsonFlag          = "json"
	linkUsage         = "hold one ssh connection to a host for whoever uses it"

	linkStartFormat = "the process that runs ssh did not start: %w"

	serviceLogHint          = service.JournalCommand + " says more"
	serviceUndoHint         = "qrouton possess disable has possess do without systemd"
	serviceNoReason         = "systemd gave no reason"
	serviceEnabledText      = "systemd will start the daemon when you log in and after a crash. To undo this, run qrouton possess disable."
	serviceNotSetUpFormat   = "systemd was not set up to start the daemon: %v\n"
	serviceDisabledText     = "systemd will no longer start the daemon when you log in. One that is running carries on until qrouton possess stop."
	serviceLaterText        = "systemd does not run this daemon yet; run qrouton possess again once no work is running"
	serviceRestartCancelled = "stopped the qrouton service, which was about to start a new daemon"

	serviceOffNote           = "the service is off, so this daemon will not come back by itself; qrouton possess enable turns it on"
	serviceMaskedNote        = "the service is masked, so this daemon will not come back by itself; systemctl --user unmask qrouton.service allows it"
	serviceLeftNote          = "systemd is running or about to restart a qrouton.service that qrouton did not write, or cannot tell that it wrote, so it was left alone; systemctl --user stop qrouton.service ends it"
	serviceForeignNote       = "qrouton did not write the qrouton.service that systemd has, so it is not used"
	serviceLinkedNote        = "~/.config/systemd/user/qrouton.service is a symbolic link, which qrouton leaves alone, so the service is not used; move it aside and run qrouton possess enable to use it"
	serviceOtherBinaryFormat = "the service runs %s, so it is not used for this qrouton; qrouton possess enable switches it to this one"
	serviceOtherFoldersNote  = "the service uses other settings than this terminal, so it is not used here"
	serviceIncompatibleHint  = "to run this build's own daemon, use qrouton possess stop first"
	otherServiceFormat       = "a different qrouton, build %s, is running as a service, so this one attached to it. To run this build's own daemon, use qrouton possess stop first."

	statusServiceNoManager = "service: unavailable, because no systemd user manager answers"
	statusServiceNone      = "service: not set up"
	statusServiceMasked    = "service: masked"
	statusServiceForeign   = "service: qrouton.service was not written by qrouton, so it is not used"
	statusServiceLinked    = "service: ~/.config/systemd/user/qrouton.service is a symbolic link, so it is not used"
	statusServiceFormat    = "service: %s, for %s\n"
	statusServiceOn        = "enabled"
	statusServiceOff       = "disabled"
	statusServiceDaemon    = "service runs this daemon: %s\n"
	statusServiceStarting  = "service is starting or stopping"
	statusServiceFailed    = "service last stopped because %s; " + serviceLogHint + "\n"
	statusYes              = "yes"
	statusNo               = "no"

	serviceChoiceName = "service-choice"
	serviceChoiceMode = 0o600
	configDirMode     = 0o755

	daemonUsage    = "the daemon, as systemd starts it"
	checkFlag      = "check"
	checkFlagUsage = "only check that this build could start"
	// noSuchDaemonCommand is how a build with no startup check refuses it.
	noSuchDaemonCommand = "No help topic for 'daemon'"
	rehearsalDirPattern = "check-*"
	rehearsalSocket     = "daemon.sock"
	gpuiBuildFlag       = "--build"

	notifySocketEnvVar = "NOTIFY_SOCKET"
	notifyReady        = "READY=1"
	configHomeEnvVar   = "XDG_CONFIG_HOME"
	cacheHomeEnvVar    = "XDG_CACHE_HOME"

	internalUsage       = "commands qrouton runs itself"
	internalDescription = "These commands are for qrouton itself and may change without notice."

	unknownCommandFormat   = "%w %q; run qrouton --help for the commands"
	unknownPossessFormat   = "%w %q; run qrouton possess --help for the commands"
	misplacedPossessFormat = "%w %q; did you mean qrouton possess %s?"

	shortRevision = 8
	modifiedMark  = "-modified"
	noRevision    = "(built without version control information)"

	nothingToStop        = "no qrouton daemon is running"
	stoppedText          = "stopped the qrouton daemon"
	restartedFormat      = "the daemon now runs build %s\n"
	reopenedText         = "every session that was running has been started again; an agent that could not resume says so in its terminal"
	unopenedFormat       = "not reopened: %s\n"
	reopenUnknownFormat  = "the new daemon did not say whether every session reopened; its log names them: %s\n"
	unusableFormat       = "nothing was stopped, because the installed build cannot take over: %s"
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
	openedFormat       = "opened %s — window log: %s, daemon log: %s\n"
	openedRemoteFormat = "opened %s on %s — window log: %s\n"
	notConnectedFormat = "there is no working connection to %s; run qrouton connect %s in another terminal, leave it running once it has connected, then try again"
	noSessionSubject   = "an empty workbench"

	gpuiFailedFormat   = "GPUI couldn’t start, so this is the Wails desktop. Reason: %s. Run qrouton --desktop gpui to try again."
	gpuiMissingNotice  = "GPUI is not installed, so this is the Wails desktop."
	bothDesktopsFailed = "%w; GPUI was tried first: %w"

	unscopedNotice = "systemd-run --user --scope is unavailable (it needs systemd 254 or later and a user manager), so sessions and tabs share the workbench's cgroup"

	macOSExecutablesDirName = "MacOS"
	macOSContentsDirName    = "Contents"
	macOSAppExtension       = ".app"
	homebrewBinDir          = "/opt/homebrew/bin"
	homebrewSbinDir         = "/opt/homebrew/sbin"
	localBinDir             = "/usr/local/bin"
	localSbinDir            = "/usr/local/sbin"
)

var daemonStateText = map[string]string{
	daemonStateRunning: daemonRunning, daemonStateAbsent: daemonAbsent,
	daemonStateLegacy: daemonLegacy, daemonStateUnreadable: daemonUnreadable,
}

var userBinDirs = [][]string{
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
	errUnknownCommand = errors.New("unknown command")
	errNoDaemon       = errors.New("no running daemon was found")
	errNotPossessed   = errors.New("no daemon was started; run the commands above, then qrouton possess again")
	errStopBusy       = errors.New("work is still running, so the daemon was left alone; finish or unload it, or use --force to end it")
	errStopLegacy     = errors.New("what is running is a qrouton from before the daemon, or one that will not close; quit its window, then try again")
	errTooOldToStop   = errors.New("the running daemon is too old to be told to stop; run qrouton possess first, which replaces it when idle, then stop that one")
	errStillStopping  = errors.New("the daemon has not finished stopping; its log says why")

	errConnectArgs = errors.New("name one host, after any options")
	errConnectMode = errors.New("use --check or --json, not both")

	errWorkbenchRunning = errors.New(`a qrouton workbench is already open — use "+ New session" in it`)
	errTwoTickets       = errors.New("--ticket and --linear-issue both name a ticket; use one")
	errLegacyWorkbench  = errors.New("the running qrouton workbench cannot open tickets; quit and restart it, then try again")
)

const (
	browserStartLogFormat  = "browser start: not serving: %v"
	reopenListLogFormat    = "daemon: cannot read which sessions to reopen: %v"
	reopeningLogFormat     = "daemon: sessions to reopen after the restart: %s"
	dropListLogFormat      = "daemon: cannot forget the sessions to reopen: %v"
	restoreFailedLogFormat = "daemon: cannot publish its descriptor again: %v"
	installedLogFormat     = "daemon: installed build %s is waiting"
	unfitLogFormat         = "daemon: installed build %q cannot start: %v"
	uncheckedLogFormat     = "daemon: %s changed, but cannot say which build it is: %v"
	unfinishedLogFormat    = "daemon: %s is build %s, but the qrouton-gpui beside it is not"
	pinFailedLogFormat     = "daemon: sessions will run the installed binary, whichever build that becomes: %v"

	markFailedLogFormat  = "daemon: cannot tell windows that it was stopped: %v"
	briefFailedLogFormat = "daemon: the service took over without this daemon's environment or ticket: %v"

	launchQuotaFormat      = "Couldn’t open Qrouton. Your disk quota is exhausted in %s. Free space there or request a higher quota, then try again."
	launchFullFormat       = "Couldn’t open Qrouton. The filesystem containing %s is full. Free space there, then try again."
	olderBuildNotice       = "Your work continues on the older workbench. To apply the update, finish or unload running sessions and tabs, then open qrouton again."
	legacyOlderBuildNotice = "the workbench is still on an older build because it has work running; finish or unload it, then open qrouton again"
	unknownBuildNotice     = "the running workbench is too old to be refreshed; finish its work, stop it, then open qrouton again"
	rootPendingNotice      = "the new sessions root or thoughts folders apply once running sessions and tabs are finished or unloaded and qrouton is opened again"
	ticketLostNotice       = "the ticket that was waiting did not reach the new daemon, so open it again"
	browserPortNotice      = "browserStart.port applies once the workbench daemon restarts"
	configUnappliedFormat  = "config.json was not applied: %v"
	successorFailedFormat  = "a fresh workbench daemon did not start, so the running one carries on: %v"
)
