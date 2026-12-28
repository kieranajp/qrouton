package link

const (
	slowFormat   = "%s took longer than %v to answer"
	silentFormat = "qrouton on %s did not answer: %v"

	busyFormat = "Another connection to %s is waiting for an answer at its prompt."

	connectedFormat = "Connected to %s, qrouton %s\n"
	againFormat     = "Lost the connection to %s. Trying again.\n"
	versionFormat   = "%s runs qrouton %s, which cannot talk to this one, %s."
	nobodyToAsk     = "There was no terminal, so ssh could not ask anything."

	askpassRequire = "SSH_ASKPASS_REQUIRE"
	askNever       = "never"
)
