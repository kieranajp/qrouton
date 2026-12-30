package service

import "time"

// FakeSystemctlEnvVar names the stand-in that a test binary runs instead of the
// real systemctl, and that a daemon it starts inherits.
const FakeSystemctlEnvVar = "QROUTON_TEST_SYSTEMCTL"

const (
	// JournalCommand shows the log of a daemon that systemd runs.
	JournalCommand = "journalctl --user -u qrouton"

	// DaemonSubcommand follows qrouton's internal command in the unit.
	DaemonSubcommand = "daemon"

	daemonArguments = " internal " + DaemonSubcommand

	unitName      = "qrouton.service"
	unitDir       = ".config/systemd/user"
	unitDirMode   = 0o755
	unitMode      = 0o644
	systemctlName = "systemctl"
	userFlag      = "--user"
	noBlockFlag   = "--no-block"
	propertyFlag  = "--property="
	jsonFlag      = "--output=json"

	settleInterval = 100 * time.Millisecond
)

var commandTimeout = 5 * time.Second

func SetCommandTimeoutForTest(d time.Duration) func() {
	previous := commandTimeout
	commandTimeout = d
	return func() { commandTimeout = previous }
}

const (
	activeActive       = "active"
	activeActivating   = "activating"
	activeDeactivating = "deactivating"
	activeReloading    = "reloading"
	activeInactive     = "inactive"
	activeFailed       = "failed"

	subAutoRestart       = "auto-restart"
	subAutoRestartQueued = "auto-restart-queued"

	resultSuccess    = "success"
	resultTimeout    = "timeout"
	resultStartLimit = "start-limit-hit"
)

const (
	reasonMasked        = "the service is masked"
	reasonSkippedFormat = "its program, %s, is missing or cannot be run"
	reasonServing       = "another qrouton daemon was already running"
	reasonConfig        = "config.json cannot be used"
	reasonStartLimit    = "it failed too many times in five minutes"
	reasonTimeout       = "it was not ready within 20 seconds"
	reasonSignalFormat  = "it was ended by signal %d"
	reasonExitFormat    = "it exited with code %d"
	reasonResultFormat  = "systemd reports %s"
)

const (
	configHomeEnvVar   = "XDG_CONFIG_HOME"
	cacheHomeEnvVar    = "XDG_CACHE_HOME"
	configHomeFallback = ".config"
	cacheHomeFallback  = ".cache"

	unitMark          = "# Written by qrouton."
	execPrefix        = "ExecStart="
	environmentPrefix = "Environment="
	unsetPrefix       = "UnsetEnvironment="
	overrideEnvVars   = "QROUTON_ROOT QROUTON_ORGS"
	noExpansion       = ":"
	execPrefixes      = "@-:+!|"

	// systemctl show describes a program as "{ path=/a ; argv[]=/a b ; ... }".
	shownPathPrefix = "{ path="
	shownArguments  = " ; argv[]="
	shownFieldEnd   = " ;"

	unitTemplate = unitMark + `
[Unit]
ConditionFileIsExecutable=%s
StartLimitIntervalSec=300
StartLimitBurst=5

[Service]
Type=notify
%s` + execPrefix + `%s` + daemonArguments + `
TimeoutStartSec=20
Restart=on-failure
RestartSec=1
SuccessExitStatus=143
RestartForceExitStatus=143
RestartPreventExitStatus=69 78
KillMode=mixed
TimeoutStopSec=20
ManagedOOMPreference=avoid

[Install]
WantedBy=default.target
`
)
