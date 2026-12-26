// Package testenv keeps a test binary away from the user's own files and sockets.
//
// Not a _test.go file, so every package's TestMain can import it.
package testenv

import (
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"testing"

	"github.com/kieranajp/qrouton/internal/workbench"
)

// Main runs m with the XDG directories and the control sockets in a scratch
// directory. A goroutine that outlives its test still writes there.
func Main(m *testing.M) int {
	// macOS caps a socket path at 104 bytes, which its default temp dir overruns.
	parent := "/tmp"
	if runtime.GOOS == "windows" {
		parent = ""
	}
	scratch, err := os.MkdirTemp(parent, "qrtest")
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
	workbench.SetSocketRootForTest(filepath.Join(scratch, "s"))
	return m.Run()
}

func fail(err error) int {
	fmt.Fprintln(os.Stderr, err)
	return 1
}
