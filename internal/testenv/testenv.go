// Package testenv keeps a test binary away from the user's own files and sockets.
//
// Not a _test.go file, so every package's TestMain can import it.
package testenv

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/kieranajp/qrouton/internal/service"
	"github.com/kieranajp/qrouton/internal/shellenv"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// noManager is a systemctl on a machine where no user manager runs.
const noManager = "#!/bin/sh\necho 'Failed to connect to bus: No medium found' >&2\nexit 1\n"

// Main runs m with the XDG directories and the control sockets in a scratch
// directory, and with no systemd user manager and no account with a shell. A
// goroutine that outlives its test still writes there.
func Main(m *testing.M) int {
	// macOS caps a socket path at 104 bytes, which its default temp dir overruns.
	scratch, err := os.MkdirTemp("/tmp", "qrtest")
	if err != nil {
		return fail(err)
	}
	defer os.RemoveAll(scratch)
	for _, name := range []string{"XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME"} {
		dir := filepath.Join(scratch, name)
		if err := os.Mkdir(dir, 0o700); err != nil {
			return fail(err)
		}
		if err := os.Setenv(name, dir); err != nil {
			return fail(err)
		}
	}
	systemctl := filepath.Join(scratch, "systemctl")
	if err := os.WriteFile(systemctl, []byte(noManager), 0o700); err != nil {
		return fail(err)
	}
	if err := os.Setenv(service.FakeSystemctlEnvVar, systemctl); err != nil {
		return fail(err)
	}
	accounts := filepath.Join(scratch, "accounts")
	if err := errors.Join(os.Mkdir(accounts, 0o700), os.Setenv(shellenv.FakeAccountsEnvVar, accounts)); err != nil {
		return fail(err)
	}
	if existing := os.Getenv("GORACE"); existing == "" {
		if err := os.Setenv("GORACE", "atexit_sleep_ms=0"); err != nil {
			return fail(err)
		}
	} else if !strings.Contains(existing, "atexit_sleep_ms=") {
		if err := os.Setenv("GORACE", "atexit_sleep_ms=0 "+existing); err != nil {
			return fail(err)
		}
	}
	workbench.SetSocketRootForTest(filepath.Join(scratch, "s"))
	return m.Run()
}

func fail(err error) int {
	fmt.Fprintln(os.Stderr, err)
	return 1
}
