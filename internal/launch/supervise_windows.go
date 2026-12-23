package launch

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"syscall"

	"github.com/kieranajp/qrouton/internal/hostos"
	"golang.org/x/sys/windows"
)

// relaunchEventFormat names the event that stands in for SIGUSR1, by the
// supervisor's pid.
const relaunchEventFormat = `Local\qrouton-relaunch-%d`

var batchExtensions = []string{".cmd", ".bat"}

func relaunchEventName(pid int) (*uint16, error) {
	return windows.UTF16PtrFromString(fmt.Sprintf(relaunchEventFormat, pid))
}

func listenForRelaunch() (<-chan os.Signal, func(), error) {
	name, err := relaunchEventName(os.Getpid())
	if err != nil {
		return nil, nil, err
	}
	asked, err := windows.CreateEvent(nil, 0, 0, name)
	if err != nil {
		return nil, nil, err
	}
	stop, err := windows.CreateEvent(nil, 0, 0, nil)
	if err != nil {
		windows.CloseHandle(asked)
		return nil, nil, err
	}
	relaunch := make(chan os.Signal, 1)
	done := make(chan struct{})
	go func() {
		defer close(done)
		for {
			event, err := windows.WaitForMultipleObjects([]windows.Handle{stop, asked}, false, windows.INFINITE)
			if err != nil || event != windows.WAIT_OBJECT_0+1 {
				return
			}
			select {
			case relaunch <- syscall.SIGHUP:
			default:
			}
		}
	}()
	return relaunch, func() {
		_ = windows.SetEvent(stop)
		<-done
		windows.CloseHandle(asked)
		windows.CloseHandle(stop)
	}, nil
}

func askRelaunch(pid int) {
	name, err := relaunchEventName(pid)
	if err != nil {
		return
	}
	event, err := windows.OpenEvent(windows.EVENT_MODIFY_STATE, false, name)
	if err != nil {
		return
	}
	defer windows.CloseHandle(event)
	_ = windows.SetEvent(event)
}

func terminateRunner(cmd *exec.Cmd) { _ = hostos.KillTree(cmd.Process.Pid) }

// checkRunner refuses a batch file: cmd.exe re-reads its command line, and cuts
// or mangles the JSON and the multi-line prompt a runner is launched with.
func checkRunner(command string) error {
	path, err := exec.LookPath(command)
	if err != nil {
		return err
	}
	if slices.Contains(batchExtensions, strings.ToLower(filepath.Ext(path))) {
		return fmt.Errorf("%w: %s", ErrBatchRunner, path)
	}
	return nil
}
