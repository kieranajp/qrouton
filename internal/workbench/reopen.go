package workbench

import (
	"encoding/json"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"time"

	"github.com/kieranajp/qrouton/internal/atomicfile"
)

// ReopenList is what a daemon that stops its work leaves for the next one. It
// must never hold an environment.
type ReopenList struct {
	// Socket is that daemon's own. Its agents have ended once this stops answering.
	Socket string `json:"socket"`
	// Root is the sessions folder they ran in, since another may hold the same names.
	Root     string    `json:"root"`
	Written  time.Time `json:"written"`
	Sessions []string  `json:"sessions"`
	// Rail is the order the user keeps every session in.
	Rail []string `json:"rail,omitempty"`
}

func SaveReopen(list ReopenList) error {
	body, err := json.Marshal(list)
	if err != nil {
		return err
	}
	dir, err := SocketDirectory()
	if err != nil {
		return err
	}
	return atomicfile.Replace(filepath.Join(dir, reopenName), body, descriptorMode)
}

// ReadReopen answers an empty list when none was left, or only an old one.
func ReadReopen() (list ReopenList, err error) {
	dir, err := SocketDirectory()
	if err != nil {
		return list, err
	}
	body, err := os.ReadFile(filepath.Join(dir, reopenName))
	if errors.Is(err, fs.ErrNotExist) {
		return list, nil
	}
	if err == nil {
		err = json.Unmarshal(body, &list)
	}
	if err != nil || time.Since(list.Written) > reopenLimit {
		return ReopenList{}, errors.Join(err, DropReopen())
	}
	return list, nil
}

func DropReopen() error {
	dir, err := SocketDirectory()
	if err != nil {
		return err
	}
	if err := os.Remove(filepath.Join(dir, reopenName)); !errors.Is(err, fs.ErrNotExist) {
		return err
	}
	return nil
}
