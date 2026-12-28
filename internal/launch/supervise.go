package launch

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"os/exec"
	"os/signal"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/kieranajp/qrouton/internal/atomicfile"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// terminateGrace is how long a signalled runner gets to exit on SIGTERM before
// it is killed outright. desktop has its own for the PTYs it owns; the two bound
// different processes and need not agree.
const terminateGrace = 3 * time.Second

// Supervise owns one session runner and reloads its manifest on SIGUSR1.
// An unsignalled runner exit ends the conversation terminal.
func Supervise(dir string, r Runner, handle workbench.Handle, editor EditorCommand, resume bool) error {
	if err := sessionpaths.CheckPrivate(dir); err != nil {
		return err
	}
	if err := writePID(dir); err != nil {
		return err
	}
	defer os.Remove(sessionpaths.AgentPID(dir))
	qroutonBin, err := os.Executable()
	if err != nil {
		return err
	}
	initialPrompt, err := takeInitialPrompt(dir)
	if err != nil {
		return err
	}
	if initialPrompt != "" {
		resume = false
	}
	relaunch := make(chan os.Signal, 1)
	signal.Notify(relaunch, syscall.SIGUSR1)
	defer signal.Stop(relaunch)
	generation := firstRunnerGeneration()
	if generation == 0 {
		generation = 1
	}
	// A resume whose conversation has gone is spent on the fallback below rather
	// than ending the terminal. Once per supervisor, so a runner that keeps
	// failing still stops instead of relaunching forever.
	freshStart := true
	for {
		if err := StampAssets(dir); err != nil {
			return err
		}
		// An escalation hands over the brief, not the conversation. The marker is on
		// disk rather than in this loop, so a restart between the escalation and
		// this launch still starts the orchestrator fresh.
		if tookHandoff(dir) {
			resume = false
		}
		var named session.Conversation
		if resume {
			named, resume = resumable(r, dir)
		}
		notice, err := takeAgentNotice(dir)
		if err != nil {
			return err
		}
		prompt := initialPrompt
		if resume {
			prompt = notice
		} else if notice != "" {
			prompt = strings.TrimSpace(initialPrompt + noticeSeparator + notice)
		}
		if err := announceRunnerGeneration(handle, r.ID, generation); err != nil {
			return err
		}
		// After the announcement, so the workbench drops any late hook from the runner this one replaces.
		if !resume {
			if err := session.ClearConversation(dir); err != nil {
				return err
			}
		}
		argv, env, err := runnerLaunch(r, qroutonBin, dir, editor, handle, generation, resume, prompt)
		if err != nil {
			return err
		}
		initialPrompt = ""
		env = workbench.WithEnv(env, EditorEnvVar, editor.Marshal())
		before, _ := os.Stat(named.Transcript)
		signalled, err := runAgent(argv, env, dir, relaunch)
		if err != nil && !signalled && named.ID != "" {
			return keepForReload(dir, named, notice, before, err)
		}
		// A resume of the last conversation that finds none gets one fresh start, with the notice as its opening prompt.
		if err != nil && !signalled && resume && freshStart {
			freshStart = false
			resume = false
			initialPrompt = notice
			generation++
			continue
		}
		if err != nil || !signalled {
			return err
		}
		// Signal-driven reloads keep the conversation unless a handoff is pending.
		generation++
		resume = true
	}
}

// resumable is the recorded conversation a resume names, with the transcript
// where this launch's runner will look for it. A transcript known to be missing
// there means no resume: the runner could not find it.
func resumable(r Runner, dir string) (session.Conversation, bool) {
	c, ok := namedConversation(r, dir)
	if !ok {
		return session.Conversation{}, true
	}
	if state, err := StateDir(r.ID, r.Profile, os.Environ()); err == nil {
		if located, err := TranscriptIn(r.ID, c.Transcript, state); err == nil {
			c.Transcript = located
		}
	}
	if _, err := os.Stat(c.Transcript); errors.Is(err, fs.ErrNotExist) {
		return session.Conversation{}, false
	}
	return c, true
}

// keepForReload ends the supervisor with the record kept. The notice goes back
// on the queue unless a write to the transcript since the launch shows the
// conversation took it.
func keepForReload(dir string, c session.Conversation, notice string, before fs.FileInfo, failed error) error {
	var requeued error
	if notice != "" && !transcriptChanged(c.Transcript, before) {
		requeued = session.QueueAgentNotice(dir, notice)
	}
	return errors.Join(fmt.Errorf("%w: %s: %w", ErrKeptForReload, c.ID, failed), requeued)
}

// transcriptChanged compares stats, not the wall clock: Linux stamps mtimes from
// a coarse clock that can trail time.Now by milliseconds.
func transcriptChanged(path string, before fs.FileInfo) bool {
	after, err := os.Stat(path)
	if err != nil {
		return false
	}
	return before == nil || after.Size() != before.Size() || !after.ModTime().Equal(before.ModTime())
}

var firstRunnerGeneration = func() uint64 { return uint64(time.Now().UnixNano()) }

var announceRunnerGeneration = func(handle workbench.Handle, provider string, generation uint64) error {
	ctx, cancel := context.WithTimeout(context.Background(), generationSignalTimeout)
	defer cancel()
	return handle.RunnerGeneration(ctx, provider, generation)
}

func takeInitialPrompt(dir string) (string, error) {
	return takePrompt(sessionpaths.InitialPrompt(dir))
}

func takeAgentNotice(dir string) (string, error) {
	notices, err := session.TakeAgentNotices(dir)
	return session.JoinAgentNotices(notices), err
}

func takePrompt(path string) (string, error) {
	prompt, err := os.ReadFile(path)
	if os.IsNotExist(err) {
		return "", nil
	}
	if err != nil {
		return "", err
	}
	if err := os.Remove(path); err != nil {
		return "", err
	}
	return string(prompt), nil
}

// tookHandoff consumes the pending-handoff marker, reporting whether this launch
// is the one that owes a fresh conversation. Remove succeeds for exactly one
// caller, so the marker cannot be claimed twice.
func tookHandoff(dir string) bool {
	return os.Remove(sessionpaths.HandoffPending(dir)) == nil
}

// runAgent runs one runner until it exits on its own (false) or a relaunch
// signal arrives (true), terminating the child first in the latter case. A
// package variable so tests can swap the exec for a closure.
var runAgent = func(argv, env []string, dir string, relaunch <-chan os.Signal) (bool, error) {
	cmd := exec.Command(argv[0], argv[1:]...)
	cmd.Dir = dir
	cmd.Env = env
	cmd.Stdin, cmd.Stdout, cmd.Stderr = os.Stdin, os.Stdout, os.Stderr
	if err := cmd.Start(); err != nil {
		return false, err
	}
	exited := make(chan error, 1)
	go func() { exited <- cmd.Wait() }()
	select {
	case err := <-exited:
		return false, err
	case <-relaunch:
		_ = cmd.Process.Signal(syscall.SIGTERM)
		select {
		case <-exited:
		case <-time.After(terminateGrace):
			_ = cmd.Process.Kill()
			<-exited
		}
		return true, nil
	}
}

func writePID(dir string) error {
	if err := sessionpaths.MakeDir(dir); err != nil {
		return err
	}
	return atomicfile.Replace(sessionpaths.AgentPID(dir), []byte(strconv.Itoa(os.Getpid())), 0o644)
}

// SignalSupervisor pokes a session's agent supervisor to relaunch its runner
// from the fresh manifest. Best-effort: with no pid file or no live
// supervisor, the mode change still takes effect on the next launch.
func SignalSupervisor(dir string) {
	if pid, ok := session.ReadAgentPID(dir); ok {
		_ = syscall.Kill(pid, syscall.SIGUSR1)
	}
}
