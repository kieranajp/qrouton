package hostos

import (
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"syscall"

	"golang.org/x/sys/windows"
)

// PrivateModes is false: Windows keeps access in ACLs, and every mode reads as
// open to all.
const PrivateModes = false

// NoFollow is nothing here; O_EXCL already refuses an existing link.
const NoFollow = 0

// NewSession gives cmd a hidden console, which its own children then share
// rather than each opening a window. A new process group as well would turn
// Ctrl+C off for all of them.
func NewSession(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{CreationFlags: windows.CREATE_NO_WINDOW}
}

// NewGroup starts cmd so that KillTree can end it, which any child here allows.
func NewGroup(cmd *exec.Cmd) {
	cmd.SysProcAttr = &syscall.SysProcAttr{CreationFlags: windows.CREATE_NEW_PROCESS_GROUP}
}

// TerminateTree is KillTree: a console process has no SIGTERM to be sent.
func TerminateTree(pid int) error { return KillTree(pid) }

// KillTree ends pid and everything it spawned, and answers os.ErrProcessDone
// when it has already gone.
func KillTree(pid int) error {
	if !Alive(pid) {
		return os.ErrProcessDone
	}
	cmd := exec.Command(taskkillBin, taskkillTree, taskkillForce, taskkillPID, strconv.Itoa(pid))
	NewSession(cmd)
	if err := cmd.Run(); err != nil && Alive(pid) {
		return err
	}
	return nil
}

// Alive reports whether a process still answers to pid. Access denied is a live
// process owned by another user.
func Alive(pid int) bool {
	process, err := windows.OpenProcess(windows.SYNCHRONIZE, false, uint32(pid))
	if err != nil {
		return errors.Is(err, windows.ERROR_ACCESS_DENIED)
	}
	defer windows.CloseHandle(process)
	event, err := windows.WaitForSingleObject(process, 0)
	return err == nil && event == uint32(windows.WAIT_TIMEOUT)
}

// AddressInUse reports a listen that failed because the address is taken.
// syscall.EADDRINUSE is a number Go made up, which Winsock never returns.
func AddressInUse(err error) bool { return errors.Is(err, windows.WSAEADDRINUSE) }

// ConnectionRefused reports a dial that found nothing listening.
func ConnectionRefused(err error) bool { return errors.Is(err, windows.WSAECONNREFUSED) }

// DiskFull reports a write that found no space left on its volume.
func DiskFull(err error) bool {
	return errors.Is(err, windows.ERROR_DISK_FULL) || errors.Is(err, windows.ERROR_HANDLE_DISK_FULL)
}

// QuotaExceeded reports a write past what this user may store.
func QuotaExceeded(err error) bool { return errors.Is(err, windows.ERROR_DISK_QUOTA_EXCEEDED) }

// FileID names the volume an open file is on and the file within it.
func FileID(file *os.File) (volume, id uint64, err error) {
	var info windows.ByHandleFileInformation
	if err := windows.GetFileInformationByHandle(windows.Handle(file.Fd()), &info); err != nil {
		return 0, 0, err
	}
	return uint64(info.VolumeSerialNumber), uint64(info.FileIndexHigh)<<32 | uint64(info.FileIndexLow), nil
}

func Symlink(target, link string) error {
	err := os.Symlink(target, link)
	if errors.Is(err, windows.ERROR_PRIVILEGE_NOT_HELD) {
		return fmt.Errorf("%w: %w", ErrSymlinkPrivilege, err)
	}
	return err
}

// PosixTool is the command that runs a POSIX tool such as sh. Git for Windows
// ships them but leaves them off PATH, so they are found from git itself.
func PosixTool(name string) string {
	if root := gitRoot(); root != "" {
		return filepath.Join(append(append([]string{root}, posixToolsDir...), name+ExeSuffix)...)
	}
	return name
}

var gitRoot = sync.OnceValue(func() string {
	cmd := exec.Command(gitBin, gitExecPathFlag)
	NewSession(cmd)
	out, err := cmd.Output()
	if err != nil {
		return ""
	}
	dir := filepath.FromSlash(strings.TrimSpace(string(out)))
	for {
		tools := filepath.Join(append([]string{dir}, posixToolsDir...)...)
		if info, err := os.Stat(tools); err == nil && info.IsDir() {
			return dir
		}
		parent := filepath.Dir(dir)
		if parent == dir {
			return ""
		}
		dir = parent
	}
})
