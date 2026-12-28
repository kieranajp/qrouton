package sessionpaths

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
)

const privateDirMode = 0o755

// ErrNotRealDirectory means a session-private directory is a link or a file. A
// link would send what qrouton or an agent writes outside the session.
var ErrNotRealDirectory = errors.New("session-private path is not a real directory")

// CheckPrivate reports what would send a launch's writes out of the session.
func CheckPrivate(root string) error {
	for _, path := range []string{Scratch(root), CanonicalPrompts(root)} {
		if err := CheckReal(root, path); err != nil {
			return err
		}
	}
	return nil
}

// CheckReal refuses a link or a file at path or on the way to it from root. It
// looks only below root, which may itself be reached through a link. A path that
// does not exist yet is fine.
func CheckReal(root, path string) error {
	rel, err := filepath.Rel(root, path)
	if err != nil {
		return err
	}
	at := root
	for _, part := range strings.Split(rel, string(filepath.Separator)) {
		at = filepath.Join(at, part)
		info, err := os.Lstat(at)
		if os.IsNotExist(err) {
			return nil
		}
		if err != nil {
			return err
		}
		if !info.IsDir() {
			return fmt.Errorf("%w: move or remove %s, then try again", ErrNotRealDirectory, at)
		}
	}
	return nil
}

// MakeDir makes the session-private directory, refusing one that is a link.
func MakeDir(root string) error {
	if err := CheckReal(root, Dir(root)); err != nil {
		return err
	}
	return os.MkdirAll(Dir(root), privateDirMode)
}
