package shellenv_test

import (
	"os"
	"testing"

	"github.com/kieranajp/qrouton/internal/shellenv"
	"github.com/kieranajp/qrouton/internal/testenv"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// TestMain also acts as the helper that a fake shell runs, in the test's own
// socket folder.
func TestMain(m *testing.M) {
	if root := os.Getenv("QR_HELPER"); root != "" {
		workbench.SetSocketRootForTest(root)
		if err := shellenv.Send(os.Args[len(os.Args)-1]); err != nil {
			os.Exit(3)
		}
		os.Exit(0)
	}
	os.Exit(testenv.Main(m))
}
