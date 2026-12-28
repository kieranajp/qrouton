package remote

const (
	RelayCommand = "relay"

	// loginRelay is what ssh runs. A login shell finds a qrouton that a plain
	// remote command would miss. Both ends must agree on it, on relayMark and on
	// the exit codes, whichever of them is the newer build.
	loginRelay = `exec "$SHELL" -l -c "exec qrouton internal ` + RelayCommand + `"`
	relayMark  = "qrouton relay: connected"

	exitNoDaemon = 4
	silentFormat = "ssh could not reach qrouton on %s: %v"
)

type answer struct {
	format string
	cause  error
}

// exitAnswers explain how the far end answered. A build with no relay exits with 3.
var exitAnswers = map[int]answer{
	3:            {"qrouton on %s is too old to connect to. Upgrade it there, then run qrouton possess", ErrTooOld},
	exitNoDaemon: {"qrouton isn't running on %s. Run qrouton possess there", ErrNoDaemon},
	127:          {"%s's login shell cannot find qrouton", ErrNotFound},
}

// refusals are ssh's words for a sign-in that trying again will not mend.
var refusals = []struct {
	words string
	cause error
}{
	{"Host key verification failed", ErrHostKey},
	{"Permission denied", ErrRefused},
	{"Too many authentication failures", ErrRefused},
}
