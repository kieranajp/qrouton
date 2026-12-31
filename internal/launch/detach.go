package launch

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
)

const (
	readyTimeout  = 20 * time.Second
	hostTimeout   = 3 * time.Minute
	readyInterval = 25 * time.Millisecond

	// What a window writes to its launcher's file.
	windowReady      = "ready"
	windowFailed     = "failed: "
	windowCannotDraw = "cannot draw: "

	logMode = 0o600
	dirMode = 0o755
)

// WorkbenchSpec is what the detached process is told to open. An empty
// SessionRoot opens on no session at all, which is where the assembly overlay
// draws.
type WorkbenchSpec struct {
	Daemon      bool   `json:"daemon,omitempty"`
	Ready       string `json:"ready,omitempty"`
	SessionRoot string `json:"session_root,omitempty"`
	Socket      string `json:"socket"`
	// Host is the machine a window reaches over ssh, or empty for this one. Its
	// Socket is then only an address for files beside it. Asker takes ssh's questions.
	Host   string `json:"host,omitempty"`
	Asker  string `json:"asker,omitempty"`
	Runner string `json:"runner,omitempty"`
	Resume bool   `json:"resume,omitempty"`
	// Reopens is the socket of a daemon whose sessions this one must take up before
	// it publishes.
	Reopens      string `json:"reopens,omitempty"`
	Ticket       string `json:"ticket,omitempty"`
	TicketPrompt string `json:"ticket_prompt,omitempty"`
	// Zero when no editor resolved, which the session runs without.
	Editor EditorCommand `json:"editor"`
	// Scoped is the CLI's probe for a systemd user manager; the workbench and every
	// child it starts are wrapped in scopes or none are.
	Scoped bool `json:"scoped,omitempty"`
	// Interactive says the environment came from a terminal, which a launch
	// without one must not replace.
	Interactive bool `json:"interactive,omitempty"`
	// Notices are shown in the window when no terminal can print them.
	Notices []string `json:"notices,omitempty"`
	// Session is the one a window opens on. Empty, or not found, is the dashboard.
	Session string `json:"session,omitempty"`
}

func (s WorkbenchSpec) Marshal() string {
	b, _ := json.Marshal(s)
	return string(b)
}

func ParseWorkbenchSpec(s string) (WorkbenchSpec, error) {
	var spec WorkbenchSpec
	if err := json.Unmarshal([]byte(s), &spec); err != nil {
		return WorkbenchSpec{}, fmt.Errorf("%s: %w", specParseError, err)
	}
	if spec.Socket == "" {
		return WorkbenchSpec{}, fmt.Errorf("%w: %q", ErrWorkbenchSpecIncomplete, s)
	}
	return spec, nil
}

// WorkbenchArgv is the detached process's own command: this binary again, with
// the marker that makes it run the event loop instead of assembling a session.
// A scoped workbench gets a fresh scope of its own that systemd-oomd ranks last.
func WorkbenchArgv(qroutonBin string, spec WorkbenchSpec) []string {
	argv := []string{qroutonBin, workbenchSpecFlag, spec.Marshal()}
	if !spec.Scoped {
		return argv
	}
	return userscope.Wrap(argv, userscope.WorkbenchUnit(), userscope.AvoidOOMKill)
}

// Detach starts argv in a session of its own and returns once it answers on
// socket. Setsid is what lets the workbench outlive the shell that started it,
// including a terminal closed the moment the prompt comes back; its stdio goes
// to log for the same reason.
func Detach(ctx context.Context, argv, env []string, socket, log string) error {
	return detach(ctx, argv, env, socket, log, readyTimeout, readyInterval, workbench.Published)
}

// DetachLink starts the process that holds an ssh link, and returns once it
// listens at socket.
func DetachLink(ctx context.Context, bin, host string, env []string, socket, log string) error {
	argv := []string{bin, InternalCommand, LinkSubcommand, host}
	if userscope.Available() {
		argv = userscope.Wrap(argv, userscope.WorkbenchUnit(), userscope.AvoidOOMKill)
	}
	return detach(ctx, argv, env, socket, log, readyTimeout, readyInterval, workbench.Answered)
}

// Cancelling a pending launch ends the window and its SSH process together.
func DetachDesktop(ctx context.Context, bin string, spec WorkbenchSpec, env []string, log string) error {
	limit := readyTimeout
	if spec.Host != "" {
		limit = hostTimeout
	}
	return detachWindow(ctx, spec.Socket, env, log, limit, func(ready string) []string {
		spec.Ready = ready
		return WorkbenchArgv(bin, spec)
	})
}

func detachWindow(ctx context.Context, socket string, env []string, log string, timeout time.Duration, argv func(string) []string) error {
	file, err := os.CreateTemp(filepath.Dir(socket), "window-")
	if err != nil {
		return err
	}
	defer os.Remove(file.Name())
	defer file.Close()
	if err := checkWritable(file); err != nil {
		return err
	}
	name := filepath.Base(file.Name())
	ctx, giveUp := context.WithCancel(ctx)
	defer giveUp()
	var refusal error
	err = detach(ctx, argv(name), env, file.Name(), log, timeout, readyInterval, func(path string) bool {
		info, err := file.Stat()
		if err != nil || info.Size() == 0 {
			return false
		}
		current, err := os.Lstat(path)
		if err != nil || !os.SameFile(info, current) {
			return false
		}
		if refusal = readRefusal(file, info.Size()); refusal != nil {
			// Ends a window that says it failed and then hangs.
			giveUp()
			return false
		}
		return true
	})
	return cmp.Or(refusal, err)
}

func readRefusal(file io.ReaderAt, size int64) error {
	answer, err := io.ReadAll(io.NewSectionReader(file, 0, size))
	if err != nil {
		return err
	}
	if reason, ok := strings.CutPrefix(string(answer), windowCannotDraw); ok {
		return fmt.Errorf("%w: %s", ErrCannotDraw, reason)
	}
	if reason, ok := strings.CutPrefix(string(answer), windowFailed); ok {
		return errors.New(reason)
	}
	return nil
}

// WindowReady acknowledges the launcher's one-use file in the socket directory.
func (s WorkbenchSpec) WindowReady() error { return s.answer(windowReady) }

// WindowFailed gives the launcher the reason there will be no window.
func (s WorkbenchSpec) WindowFailed(reason error) error {
	return s.answer(windowFailed + reason.Error())
}

func (s WorkbenchSpec) answer(text string) error {
	if s.Ready == "" {
		return nil
	}
	if filepath.Base(s.Ready) != s.Ready || !strings.HasPrefix(s.Ready, "window-") {
		return ErrWorkbenchSpecIncomplete
	}
	f, err := os.OpenFile(filepath.Join(filepath.Dir(s.Socket), s.Ready), os.O_WRONLY|syscall.O_NOFOLLOW, 0)
	if err != nil {
		return err
	}
	defer f.Close()
	_, err = f.WriteString(text)
	return err
}

// Creating an empty file can succeed even when quota prevents the first write.
func checkWritable(file *os.File) error {
	if _, err := file.WriteAt([]byte{0}, 0); err != nil {
		return err
	}
	return file.Truncate(0)
}

func probeLogDirectory(log string) error {
	file, err := os.CreateTemp(filepath.Dir(log), ".probe-")
	if err != nil {
		return err
	}
	defer os.Remove(file.Name())
	defer file.Close()
	return checkWritable(file)
}

func detach(ctx context.Context, argv, env []string, socket, log string, timeout, interval time.Duration,
	ready func(string) bool,
) error {
	if err := os.MkdirAll(filepath.Dir(log), dirMode); err != nil {
		return err
	}
	file, err := os.OpenFile(log, os.O_CREATE|os.O_WRONLY|os.O_TRUNC, logMode)
	if err != nil {
		return err
	}
	defer file.Close()

	if err := checkWritable(file); err != nil {
		return err
	}

	cmd := exec.Command(argv[0], argv[1:]...)
	cmd.Env = env
	cmd.Stdout, cmd.Stderr = file, file
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	if err := cmd.Start(); err != nil {
		return fmt.Errorf("%w: %w", ErrWorkbenchNotRun, err)
	}
	var reaped atomic.Bool
	exited := make(chan error, 1)
	go func() {
		err := cmd.Wait()
		reaped.Store(true)
		exited <- err
	}()

	if err := waitReady(ctx, socket, exited, timeout, interval, ready); err != nil {
		// A workbench that never answered has no window and no way to be found
		// again, so it does not get to linger. Once the child is reaped its group
		// id is the kernel's to hand to somebody else, so only a live one is signalled.
		if cmd.Process != nil && !reaped.Load() {
			killProcessGroup(cmd.Process.Pid)
		}
		info, statErr := file.Stat()
		if statErr != nil {
			return err
		}
		if info.Size() == 0 {
			if probe := probeLogDirectory(log); errors.Is(probe, syscall.ENOSPC) || errors.Is(probe, syscall.EDQUOT) {
				return errors.Join(err, probe)
			}
			return err
		}
		return fmt.Errorf(workbenchFailureFormat, err, log)
	}
	return nil
}

// killProcessGroup ends a Setsid'd child and everything it spawned. A package
// variable so tests can watch for the signal instead of taking it.
var killProcessGroup = func(pid int) {
	_ = syscall.Kill(-pid, syscall.SIGKILL)
}

// waitReady blocks until the process endpoint is published, the child dies, or
// the deadline passes. Readiness is checked before the child's fate so a process
// that published and then exited still counts as started.
func waitReady(ctx context.Context, socket string, exited <-chan error, timeout, interval time.Duration,
	ready func(string) bool,
) error {
	deadline := time.After(timeout)
	for {
		if ready(socket) {
			return nil
		}
		select {
		case err := <-exited:
			if ready(socket) {
				return nil
			}
			if err == nil {
				return ErrWorkbenchExited
			}
			return fmt.Errorf("%w (%w)", ErrWorkbenchExited, err)
		case <-ctx.Done():
			return ctx.Err()
		case <-deadline:
			return ErrWorkbenchNotReady
		case <-time.After(interval):
		}
	}
}
