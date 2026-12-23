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
	socketTokenBytes   = 6
	socketDirMode      = 0o700
	othersWrite        = 0o022
	descriptorMode     = 0o600
	descriptorVersion  = 2
)

const (
	socketDirectoryErrorFormat = "%v: %s %s. Fix it with: %s"
	directoryOwnedFormat       = "belongs to another user (uid %d), and only one account on a machine can run qrouton"
	directoryIsSymlink         = "is a symlink"
	directoryIsFile            = "is not a directory"
	directoryWritableFormat    = "can be written to by other users (mode %04o). End any qrouton daemon still running first, since it cannot be reached once this is removed"

	removeCommand       = "rm "
	removeTreeCommand   = "rm -r "
	removeAsRootCommand = "sudo rm -r "
)

// CallTimeout bounds a request whose caller set no deadline, so a wedged
// desktop process cannot hang an agent's tool call.
const CallTimeout = 30 * time.Second
