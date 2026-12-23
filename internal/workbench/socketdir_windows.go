package workbench

import (
	"os"
	"path/filepath"
)

const (
	socketAppDirName = "qrouton"
	socketDirName    = "sock"
)

// socketDir is under the user's own local app data, whose ACL is what keeps
// other users off the socket.
func socketDir() string {
	base, err := os.UserCacheDir()
	if err != nil {
		base = os.TempDir()
	}
	return filepath.Join(base, socketAppDirName, socketDirName)
}
