package workbench

import (
	"errors"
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
	if _, err := trustedDirectory(path); err != nil && !errors.Is(err, os.ErrNotExist) {
		return err
	}
	if err := hostos.MkdirPrivate(path); err != nil {
		return err
	}
	if !hostos.OnlyOurs(path) {
		return refused(path, directoryNotOurs)
	}
	return nil
}

// trustedDirectory passes a directory others can reach, which privateDirectory
// closes to them.
func trustedDirectory(path string) (os.FileMode, error) {
	info, err := os.Lstat(path)
	if err != nil {
		return 0, err
	}
	if !info.IsDir() {
		return 0, refused(path, directoryIsFile)
	}
	return info.Mode().Perm(), nil
}

func refused(path, problem string) error {
	return &SocketDirectoryError{Path: path, Problem: problem, Fix: fmt.Sprintf(renameFormat, path, filepath.Base(path))}
}
