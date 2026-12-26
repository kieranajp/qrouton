package desktop

import (
	"errors"
	"os"
	"testing"

	"github.com/kieranajp/qrouton/internal/remote"
	"github.com/kieranajp/qrouton/internal/testenv"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/urfave/cli/v2"
)

// relayEnvVar makes the test binary the relay a fake ssh starts, for the
// daemon published in the socket directory it names.
const relayEnvVar = "QROUTON_TEST_RELAY"

func TestMain(m *testing.M) {
	if root := os.Getenv(relayEnvVar); root != "" {
		workbench.SetSocketRootForTest(root)
		if exit := cli.ExitCoder(nil); errors.As(remote.Relay(), &exit) {
			os.Exit(exit.ExitCode())
		}
		os.Exit(0)
	}
	if asker := os.Getenv(remote.AskpassEnvVar); asker != "" {
		os.Exit(remote.Askpass(asker, os.Args[1:]))
	}
	os.Exit(testenv.Main(m))
}
