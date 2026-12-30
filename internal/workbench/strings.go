package workbench

import "time"

const (
	OpQueueBugReport       = "queue-bug-report"
	OpBugReportStatus      = "bug-report-status"
	OpCancelBugReport      = "cancel-bug-report"
	BugReportPending       = "pending"
	BugReportPosting       = "posting"
	BugReportCreated       = "created"
	BugReportCancelled     = "cancelled"
	BugReportExpired       = "expired"
	BugReportFailed        = "failed"
	BugReportUnknown       = "unknown"
	BugReportReviewTimeout = 30 * time.Minute
	BugReportCallTimeout   = 2 * time.Second
)

const (
	envKeyValueSep = "="

	handleParseError = "parse session handle"
)

const (
	LifecycleStart = "start"
	LifecycleStop  = "stop"
)

// Operations the control socket understands: one per WindowHost method, plus
// the attention signal the runner's own hooks raise.
const (
	OpFocusAsset         = "focus-asset"
	OpOpen               = "open"
	OpClose              = "close"
	OpRead               = "read"
	OpViewport           = "viewport"
	OpExists             = "exists"
	OpList               = "list"
	OpPicker             = "picker"
	OpAttention          = "attention"
	OpRunnerGeneration   = "runner-generation"
	OpDelegatedLifecycle = "delegated-lifecycle"
	OpAgentEvent         = "agent-event"
	OpOpenTicket         = "open-ticket"
	OpLaunch             = "launch"
	OpStop               = "stop"
	OpRestart            = "restart"
	OpStatus             = "status"
	OpVaultSearch        = "vault-search"
	OpVaultRead          = "vault-read"
)

const (
	socketNetwork = "unix"

	socketSuffix       = ".sock"
	logSuffix          = ".log"
	windowLogSuffix    = ".window" + logSuffix
	activeName         = "active-workbench.json"
	descriptorLockName = "active-workbench.lock"
	launchLockName     = "launch.lock"
	stoppedName        = "stopped"
	reopenName         = "reopen.json"
	socketTokenBytes   = 6
	socketDirMode      = 0o700
	othersWrite        = 0o022
	descriptorMode     = 0o600
	descriptorVersion  = 2
	linkNameFormat     = "link-%d-%x"
	linkKeyBytes       = 8
)

const (
	socketDirectoryErrorFormat = "%v: %s %s. To fix it: %s"
	directoryOwnedFormat       = "belongs to another account, %s, and only one on a machine can run qrouton. Their agents may be using it, so remove it for them only once you know no qrouton of theirs is running"
	directoryNotOurs           = "belongs to another account, though only this one should use it"
	directoryIsSymlink         = "is a symlink. End any qrouton that was started through it before removing it, or nothing can reach that one again"
	directoryIsFile            = "is not a directory"
	directoryWritableFormat    = "can be written to by other users (mode %04o)"

	ownerRemovesFormat = "have %s run qrouton possess stop && rm -r %s"
	moveAsideFormat    = "mv %[1]s %[1]s.old"
	closeFormat        = "chmod 700 %s"
	othersInsideFormat = ", and holds files of %s, whose agents may be using it"
	othersStopFormat   = "have %s end their agents and stop their qrouton daemon, then run chmod 700 %s"
	// takeBackFormat keeps a running daemon's sockets, and drops only what
	// somebody else left there.
	takeBackFormat = `chmod 700 %[1]s && find %[1]s -mindepth 1 ! -user %[2]d -prune -exec rm -rf {} +`
)

// How a restart can end. Other programs read these.
const (
	RestartDone     = "restarted"
	RestartNothing  = "nothing"
	RestartRefused  = "refused"
	RestartUnusable = "unusable"
)

// reopenLimit is how long after a handover that went wrong its sessions still
// reopen by themselves.
const reopenLimit = time.Hour

// CallTimeout bounds a request whose caller set no deadline, so a wedged
// desktop process cannot hang an agent's tool call.
const CallTimeout = 30 * time.Second
