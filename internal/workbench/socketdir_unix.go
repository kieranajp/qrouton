//go:build !windows

package workbench

import (
	"os"
	"path/filepath"
	"strconv"
)

// socketRoot is not /tmp/qrouton: that is where a scratch build of the
// binary conventionally lands, and a file there would block every mkdir.
const socketRoot = "/tmp/qrouton-sock"

func userSocketDir() string {
	return filepath.Join(socketRoot, strconv.Itoa(os.Getuid()))
}
