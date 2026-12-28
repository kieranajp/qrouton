package shellenv

import (
	"errors"
	"time"
)

// FakeAccountsEnvVar names the folder where a test binary finds a getent and a
// passwd of its own, and that a daemon it starts inherits.
const FakeAccountsEnvVar = "QROUTON_TEST_ACCOUNTS"

var (
	ErrNoShell    = errors.New("the account's shell is unknown")
	ErrNoAnswer   = errors.New("it ended without reporting its environment")
	ErrIncomplete = errors.New("the environment arrived incomplete")
	ErrNotOurs    = errors.New("not a socket in qrouton's private folder")
)

const (
	getentName   = "getent"
	getentTable  = "passwd"
	passwdPath   = "/etc/passwd"
	fallback     = "/bin/sh"
	socketSuffix = ".env"
	tokenBytes   = 8
	socketMode   = 0o600
	processes    = "/proc"
	sweeps       = 3

	pathEnvVar   = "PATH"
	shellEnvVar  = "SHELL"
	termEnvVar   = "TERM"
	noTerminal   = "dumb"
	accountSep   = ":"
	accountID    = 2
	accountShell = 6

	// answerLimit is well over what Linux lets a program inherit.
	answerLimit = 16 << 20
)

const (
	noShellLogFormat = "environment: agents get systemd's, because the account's shell could not be found: %v"
	failedLogFormat  = "environment: %s as %s: %v"
	fallbackLogText  = "environment: agents get systemd's until the shell works"

	interactiveName = "an interactive login shell"
	loginName       = "a login shell"
)

var (
	// attemptWait bounds each way of running the shell. The search for it and all
	// the attempts together get no longer than one attempt each.
	attemptWait = 10 * time.Second
	// lookupWait bounds the search for the shell itself.
	lookupWait = 5 * time.Second
	// deliveryWait is for an answer sent just before the shell ended, and
	// leavingWait for a shell that has answered to end by itself.
	deliveryWait = 500 * time.Millisecond
	leavingWait  = time.Second
)

// attempts are the ways to run the shell, best first.
var attempts = []struct {
	name  string
	flags []string
}{
	{interactiveName, []string{"-i", "-l", "-c"}},
	{loginName, []string{"-l", "-c"}},
}

var (
	// systemdVars describe the daemon's own unit, and would mislead a program
	// that thinks they are about it.
	systemdVars = []string{"INVOCATION_ID", "JOURNAL_STREAM", "SYSTEMD_EXEC_PID", "MANAGERPID", "MANAGERPIDFDID", "NOTIFY_SOCKET",
		"WATCHDOG_PID", "WATCHDOG_USEC", "LISTEN_PID", "LISTEN_PIDFDID", "LISTEN_FDS", "LISTEN_FDNAMES", "FDSTORE", "MEMORY_PRESSURE_WATCH", "MEMORY_PRESSURE_WRITE"}
	// shellVars are about the shell that was run, which has gone.
	shellVars = []string{"_", "SHLVL", "PWD", "OLDPWD"}
	// accountVars are filled in from the daemon where systemd's manager has none.
	accountVars = []string{"HOME", "USER", "LOGNAME", shellEnvVar, pathEnvVar, "LANG", "XDG_RUNTIME_DIR", "DBUS_SESSION_BUS_ADDRESS"}
)
