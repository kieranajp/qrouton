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

// exitFormats explain how the far end answered. A build with no relay exits with 3.
var exitFormats = map[int]string{
	3:            "qrouton on %s is too old to connect to. Upgrade it there, then run qrouton possess",
	exitNoDaemon: "qrouton isn't running on %s. Run qrouton possess there",
	127:          "%s's login shell cannot find qrouton",
}

// refusals are ssh's words for a sign-in that trying again will not mend.
var refusals = []string{"Permission denied", "Host key verification failed", "Too many authentication failures"}
