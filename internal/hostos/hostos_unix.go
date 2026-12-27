//go:build !windows

package hostos

import (
	"errors"
	"os"
	"os/exec"
	"syscall"
)

// ExeSuffix ends the name of a program.
const ExeSuffix = ""

// PrivateModes reports whether a file's mode says who else can read it.
const PrivateModes = true

// NoFollow refuses to open through a symlink.
const NoFollow = syscall.O_NOFOLLOW

// NewSession starts cmd in a session of its own, with no terminal to prompt on.
func NewSession(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
}

// NewGroup starts cmd in a process group that KillTree can end.
func NewGroup(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
}

// TerminateTree asks a NewSession or NewGroup child and everything it spawned to
// exit, and answers os.ErrProcessDone when they already have.
func TerminateTree(pid int) error { return signalTree(pid, syscall.SIGTERM) }

// KillTree is TerminateTree without the asking.
func KillTree(pid int) error { return signalTree(pid, syscall.SIGKILL) }

func signalTree(pid int, sig syscall.Signal) error {
	err := syscall.Kill(-pid, sig)
	if errors.Is(err, syscall.ESRCH) {
		return os.ErrProcessDone
	}
	return err
}

// Alive reports whether a process still answers to pid. EPERM is a live process
// owned by another user.
func Alive(pid int) bool {
	err := syscall.Kill(pid, 0)
	return err == nil || errors.Is(err, syscall.EPERM)
}

// AddressInUse reports a listen that failed because the address is taken.
func AddressInUse(err error) bool { return errors.Is(err, syscall.EADDRINUSE) }

// ConnectionRefused reports a dial that found nothing listening.
func ConnectionRefused(err error) bool { return errors.Is(err, syscall.ECONNREFUSED) }

// DiskFull reports a write that found no space left on its volume.
func DiskFull(err error) bool { return errors.Is(err, syscall.ENOSPC) }

// QuotaExceeded reports a write past what this user may store.
func QuotaExceeded(err error) bool { return errors.Is(err, syscall.EDQUOT) }

// OnlyOurs reports whether dir is this user's and closed to every other.
func OnlyOurs(dir string) bool {
	info, err := os.Lstat(dir)
	return err == nil && info.Mode().Perm()&0o077 == 0 && info.Sys().(*syscall.Stat_t).Uid == uint32(os.Getuid())
}

// FileID names the volume an open file is on and the file within it.
func FileID(file *os.File) (volume, id uint64, err error) {
	info, err := file.Stat()
	if err != nil {
		return 0, 0, err
	}
	sys := info.Sys().(*syscall.Stat_t)
	return uint64(sys.Dev), sys.Ino, nil
}

func Symlink(target, link string) error { return os.Symlink(target, link) }

// PosixTool is the command that runs a POSIX tool such as sh.
func PosixTool(name string) string { return name }
