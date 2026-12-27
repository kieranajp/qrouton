//go:build !windows

package workbench

import (
	"errors"
	"fmt"
	"os"
	"os/user"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
)

// socketRoot is not /tmp/qrouton: that is where a scratch build of the
// binary conventionally lands, and a file there would block every mkdir.
const socketRoot = "/tmp/qrouton-sock"

func userSocketDir() string {
	return filepath.Join(socketRoot, strconv.Itoa(os.Getuid()))
}

var directoryOwner = func(info os.FileInfo) int { return int(info.Sys().(*syscall.Stat_t).Uid) }

func accountName(uid int) string {
	id := strconv.Itoa(uid)
	if account, err := user.LookupId(id); err == nil {
		return account.Username
	}
	return "uid " + id
}

// writableDirectory never has a daemon's sockets removed. In the root, only this
// user's own level is ever read, so closing it is enough, but another account's
// daemon may be below it.
func writableDirectory(path string, mode os.FileMode) error {
	refused := &SocketDirectoryError{Path: path, Problem: fmt.Sprintf(directoryWritableFormat, mode), Fix: fmt.Sprintf(closeFormat, path)}
	if path == socketDir() {
		refused.Fix = fmt.Sprintf(takeBackFormat, path, os.Getuid())
		return refused
	}
	var others []string
	entries, _ := os.ReadDir(path)
	for _, entry := range entries {
		if info, err := entry.Info(); err == nil && directoryOwner(info) != os.Getuid() {
			others = append(others, accountName(directoryOwner(info)))
		}
	}
	if len(others) > 0 {
		names := strings.Join(others, ", ")
		refused.Problem += fmt.Sprintf(othersInsideFormat, names)
		refused.Fix = fmt.Sprintf(othersStopFormat, names, path)
	}
	return refused
}

func privateDirectory(path string) error {
	if err := os.Mkdir(path, socketDirMode); err != nil && !errors.Is(err, os.ErrExist) {
		return err
	}
	mode, err := trustedDirectory(path)
	if err != nil || mode == socketDirMode {
		return err
	}
	return os.Chmod(path, socketDirMode)
}

func trustedDirectory(path string) (os.FileMode, error) {
	info, err := os.Lstat(path)
	if err != nil {
		return 0, err
	}
	owner, mode := directoryOwner(info), info.Mode().Perm()
	switch {
	case owner != os.Getuid() && path == socketDir():
		// The level above is ours alone by now, so its owner cannot reach it.
		return mode, &SocketDirectoryError{Path: path, Problem: directoryNotOurs, Fix: fmt.Sprintf(moveAsideFormat, path)}
	case owner != os.Getuid():
		// Its owner's daemon may be serving from it, which only they can tell.
		name := accountName(owner)
		return mode, &SocketDirectoryError{Path: path, Problem: fmt.Sprintf(directoryOwnedFormat, name), Fix: fmt.Sprintf(ownerRemovesFormat, name, path)}
	case info.Mode()&os.ModeSymlink != 0:
		return mode, &SocketDirectoryError{Path: path, Problem: directoryIsSymlink, Fix: "rm " + path}
	case !info.IsDir():
		return mode, &SocketDirectoryError{Path: path, Problem: directoryIsFile, Fix: fmt.Sprintf(moveAsideFormat, path)}
	case mode&othersWrite != 0:
		return mode, writableDirectory(path, mode)
	}
	return mode, nil
}

// ValidateSocketDirectory checks both levels before a launcher opens lock files.
func ValidateSocketDirectory() error {
	dir := socketDir()
	for _, path := range []string{filepath.Dir(dir), dir} {
		info, err := os.Lstat(path)
		if err != nil {
			return err
		}
		if !info.IsDir() || info.Sys().(*syscall.Stat_t).Uid != uint32(os.Getuid()) || info.Mode().Perm()&0o077 != 0 {
			return fmt.Errorf("%w: %s", ErrUnsafeSocket, path)
		}
	}
	return nil
}

func (d Discovery) ValidateSockets() error {
	if filepath.Clean(d.Socket) != d.Socket || filepath.Dir(d.Socket) != socketDir() || !strings.HasSuffix(d.Socket, socketSuffix) || d.GRPC != GRPCPath(d.Socket) {
		return ErrInvalidProcessDescriptor
	}
	for _, path := range []string{d.Socket, d.GRPC} {
		info, err := os.Lstat(path)
		if err != nil {
			return err
		}
		if info.Mode()&os.ModeSocket == 0 || info.Sys().(*syscall.Stat_t).Uid != uint32(os.Getuid()) {
			return fmt.Errorf("%w: %s", ErrUnsafeSocket, path)
		}
	}
	return nil
}
