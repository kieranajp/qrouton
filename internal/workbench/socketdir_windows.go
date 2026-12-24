package workbench

import (
	"fmt"
	"os"
	"path/filepath"

	"github.com/kieranajp/qrouton/internal/hostos"
)

const (
	socketAppDirName = "qrouton"
	socketDirName    = "sock"

	renameFormat = `ren "%s" "%s.old"`
)

// userSocketDir is under the user's own local app data, whose ACL is what keeps
// other users off the socket.
func userSocketDir() string {
	base, err := os.UserCacheDir()
	if err != nil {
		base = os.TempDir()
	}
	return filepath.Join(base, socketAppDirName, socketDirName)
}

func privateDirectory(path string) error {
	refused := &SocketDirectoryError{Path: path, Fix: fmt.Sprintf(renameFormat, path, filepath.Base(path))}
	if info, err := os.Lstat(path); err == nil && !info.IsDir() {
		refused.Problem = directoryIsFile
		return refused
	}
	if err := hostos.MkdirPrivate(path); err != nil {
		return err
	}
	if !hostos.OnlyOurs(path) {
		refused.Problem = directoryNotOurs
		return refused
	}
	return nil
}
