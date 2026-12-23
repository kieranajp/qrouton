//go:build !windows

package launch

import (
	"os"
	"os/exec"
	"os/signal"
	"syscall"
)

func listenForRelaunch() (<-chan os.Signal, func(), error) {
	relaunch := make(chan os.Signal, 1)
	signal.Notify(relaunch, syscall.SIGUSR1)
	return relaunch, func() { signal.Stop(relaunch) }, nil
}

func askRelaunch(pid int) { _ = syscall.Kill(pid, syscall.SIGUSR1) }

func terminateRunner(cmd *exec.Cmd) { _ = cmd.Process.Signal(syscall.SIGTERM) }

func checkRunner(string) error { return nil }
