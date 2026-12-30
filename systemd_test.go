package main

import (
	"bufio"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/service"
	"github.com/kieranajp/qrouton/internal/shellenv"
	"github.com/kieranajp/qrouton/internal/workbench"
)

const crashLimit = 5

// systemctlScript leaves its arguments in a folder, names the folder on the
// manager's pipe and exits as the answer there says.
const systemctlScript = `call=$(mktemp -d %[1]q/call.XXXXXX)
mkfifo "$call/code"
printf '%%s\n' "$@" > "$call/args"
echo "$call" > %[1]q/bus
read -r code < "$call/code"
cat "$call/out"
cat "$call/err" >&2
exit "$code"`

type systemctlAnswer struct {
	Out, Err string
	Code     int
}

// systemd is a user manager that runs one unit by the rules qrouton relies on.
// It starts the unit's own program, which is this test binary acting as qrouton.
type systemd struct {
	t       *testing.T
	unit    string
	dir     string
	journal *os.File

	mu      sync.Mutex
	changed *sync.Cond
	// loaded is the unit as it was when last read, at readAt.
	loaded  string
	readAt  time.Time
	enabled bool
	masked  bool
	// active and sub are systemd's names for the state.
	active, sub, result  string
	code, status, starts int
	job, stopping, again bool
	// killed counts the runs that a signal ended.
	killed  int
	process *os.Process
	calls   []string
	// found is what a launcher would have seen as the daemon said it was ready.
	found   workbench.Discovery
	version string
	// refuse makes a verb fail, and before runs ahead of the daemon's start.
	refuse string
	before func()
	// crash has the program exit at once, and failAt gives up after that many starts.
	crash  bool
	failAt int
	// crashes has that many starts fail before one works, and hang has the
	// program neither get ready nor heed SIGTERM.
	crashes int
	hang    bool
	// mute leaves that many questions about the unit unanswered.
	mute int
	// muteKilled is mute once a signal has ended a run.
	muteKilled int
	// restartAfter is RestartSec, and noticeAfter how long a death goes unseen.
	restartAfter, noticeAfter time.Duration
	closed                    bool
}

// newManagedHost is a host whose user manager answers.
func newManagedHost(t *testing.T) (*host, *systemd) {
	t.Helper()
	if !service.Supported {
		t.Skip("no systemd here")
	}
	h := newHost(t)
	s := &systemd{t: t, unit: filepath.Join(os.Getenv("HOME"), ".config/systemd/user/qrouton.service"),
		dir: filepath.Dir(fixtureSocket(t)), active: "inactive", sub: "dead", result: "success", restartAfter: 300 * time.Millisecond}
	s.changed = sync.NewCond(&s.mu)
	var err error
	if s.journal, err = os.Create(filepath.Join(s.dir, "journal")); err != nil {
		t.Fatal(err)
	}
	address := filepath.Join(s.dir, "bus")
	if err := syscall.Mkfifo(address, 0o600); err != nil {
		t.Fatal(err)
	}
	// Holding both ends keeps the pipe open between callers.
	bus, err := os.OpenFile(address, os.O_RDWR, 0)
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv(service.FakeSystemctlEnvVar, h.tool(t, "systemctl", fmt.Sprintf(systemctlScript, s.dir)))
	h.ports.env = os.Environ()
	go s.serve(bus)
	t.Cleanup(func() {
		s.mu.Lock()
		s.closed = true
		s.mu.Unlock()
		s.stop()
		if t.Failed() {
			body, _ := os.ReadFile(s.journal.Name())
			t.Logf("systemd was told %q and is %s/%s (%s %d)\njournal:\n%s", s.calls, s.active, s.sub, s.result, s.status, body)
		}
	})
	return h, s
}

func (s *systemd) serve(bus *os.File) {
	calls := bufio.NewScanner(bus)
	for calls.Scan() {
		go func(call string) {
			args, _ := os.ReadFile(filepath.Join(call, "args"))
			answer := s.do(strings.Fields(string(args)))
			_ = os.WriteFile(filepath.Join(call, "out"), []byte(answer.Out), 0o600)
			_ = os.WriteFile(filepath.Join(call, "err"), []byte(answer.Err), 0o600)
			_ = os.WriteFile(filepath.Join(call, "code"), fmt.Appendln(nil, answer.Code), 0o600)
		}(calls.Text())
	}
}

func (s *systemd) do(args []string) systemctlAnswer {
	verb := args[1]
	s.mu.Lock()
	if !strings.HasPrefix(verb, "show") {
		s.calls = append(s.calls, verb)
	}
	refused := s.refuse == verb
	s.mu.Unlock()
	if refused {
		return systemctlAnswer{Err: "refused to " + verb + "\n", Code: 1}
	}
	if verb == "stop" && slices.Contains(args, "--no-block") {
		go s.stop()
		return systemctlAnswer{}
	}
	switch verb {
	case "show":
		s.mu.Lock()
		muted := s.mute > 0
		s.mute--
		s.mu.Unlock()
		if muted {
			time.Sleep(processWait)
		}
		return systemctlAnswer{Out: s.show()}
	case "show-environment":
		found := map[string]string{"QR_MANAGER": "systemd"}
		for _, entry := range managerEnv() {
			name, value, _ := strings.Cut(entry, "=")
			found[name] = value
		}
		body, _ := json.Marshal(found)
		return systemctlAnswer{Out: string(body)}
	case "enable", "disable":
		s.set(func() { s.enabled = verb == "enable" })
	case "daemon-reload":
		s.set(func() { s.loaded = ""; s.load() })
	case "reset-failed":
		s.set(func() {
			s.starts, s.result = 0, "success"
			if s.active == "failed" {
				s.active, s.sub = "inactive", "dead"
			}
		})
	case "restart":
		s.restart()
	case "stop":
		s.stop()
	case "start":
		if !s.start() {
			return systemctlAnswer{Err: "Job for qrouton.service failed.\n", Code: 1}
		}
	}
	return systemctlAnswer{}
}

func (s *systemd) set(change func()) {
	s.mu.Lock()
	defer s.mu.Unlock()
	change()
	s.changed.Broadcast()
}

// told lists what systemd was asked to do since the last call.
func (s *systemd) told() (calls []string) {
	s.set(func() { calls, s.calls = s.calls, nil })
	return calls
}

// load reads the unit unless it is held already. One in use is held even once
// its file has changed or gone.
func (s *systemd) load() {
	info, err := os.Stat(s.unit)
	if err != nil && s.active == "inactive" {
		s.loaded = ""
	}
	if err != nil || s.loaded != "" {
		return
	}
	body, _ := os.ReadFile(s.unit)
	s.loaded, s.readAt = string(body), info.ModTime()
}

// setting is the loaded unit's value for a name.
func (s *systemd) setting(name string) string {
	_, rest, _ := strings.Cut(s.loaded, "\n"+name+"=")
	value, _, _ := strings.Cut(rest, "\n")
	return value
}

func (s *systemd) show() string {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.load()
	load, path, file, stale, runs := "not-found", "", "", "no", ""
	if s.loaded != "" {
		if info, err := os.Stat(s.unit); err != nil || info.ModTime().After(s.readAt) {
			stale = "yes"
		}
		load, path, file = "loaded", s.unit, "disabled"
		if s.enabled {
			file = "enabled"
		}
	}
	if s.masked {
		load, file = "masked", "masked"
	} else if s.loaded != "" {
		argv := s.setting("ExecStart")
		program, _, _ := strings.Cut(argv, " ")
		runs = fmt.Sprintf("ExecStart={ path=%s ; argv[]=%s ; ignore_errors=no ; start_time=[n/a] ; stop_time=[n/a] ; pid=0 ; code=(null) ; status=0/0 }\nUnsetEnvironment=%s\n",
			program, argv, s.setting("UnsetEnvironment"))
	}
	job := ""
	if s.job {
		job = "Job=7\n"
	}
	return fmt.Sprintf("LoadState=%s\nActiveState=%s\nSubState=%s\nUnitFileState=%s\nFragmentPath=%s\nNeedDaemonReload=%s\n%s%sResult=%s\nExecMainCode=%d\nExecMainStatus=%d\n",
		load, s.active, s.sub, file, path, stale, runs, job, s.result, s.code, s.status)
}

func (s *systemd) start() bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.active != "active" && !s.job && s.sub != "start" {
		s.launch()
	}
	for s.job || s.sub == "start" {
		s.changed.Wait()
	}
	return s.active == "active"
}

func (s *systemd) restart() {
	s.set(func() {
		s.job = true
		if s.process == nil {
			s.job = false
			s.launch()
			return
		}
		s.stopping, s.again = true, true
		_ = s.process.Signal(syscall.SIGTERM)
	})
}

func (s *systemd) stop() {
	s.mu.Lock()
	defer s.mu.Unlock()
	for s.process == nil && s.sub == "start" {
		s.changed.Wait()
	}
	if s.process == nil {
		if s.sub == "auto-restart" {
			s.active, s.sub = "inactive", "dead"
			s.changed.Broadcast()
		}
		return
	}
	s.stopping, s.again = true, false
	s.active, s.sub = "deactivating", "stop-sigterm"
	_ = s.process.Signal(syscall.SIGTERM)
	for s.process != nil {
		s.changed.Wait()
	}
}

// managerEnv is all that the user manager knows of this test.
func managerEnv() (env []string) {
	for _, name := range []string{"HOME", "PATH", "SHELL", runMainEnvVar, socketRootEnvVar, service.FakeSystemctlEnvVar, shellenv.FakeAccountsEnvVar} {
		env = append(env, name+"="+os.Getenv(name))
	}
	if gorace := os.Getenv("GORACE"); gorace != "" {
		env = append(env, "GORACE="+gorace)
	}
	return env
}

// launch runs the unit's program with none of the test's own environment, and
// holds mu throughout.
func (s *systemd) launch() {
	if s.closed {
		return
	}
	if s.starts++; s.starts > crashLimit {
		s.active, s.sub, s.result = "failed", "failed", "start-limit-hit"
		return
	}
	s.active, s.sub, s.result, s.code, s.status = "activating", "start", "success", 0, 0
	before := s.before
	s.load()
	notify := filepath.Join(s.dir, fmt.Sprintf("notify-%d", time.Now().UnixNano()))
	address := &net.UnixAddr{Name: notify, Net: "unixgram"}
	ready, err := net.ListenUnixgram("unixgram", address)
	if err != nil {
		s.t.Error(err)
		return
	}
	var program string
	env := append(managerEnv(), "NOTIFY_SOCKET="+notify, "INVOCATION_ID=unit", versionEnvVar+"="+s.version)
	for line := range strings.Lines(s.loaded) {
		line = strings.TrimSpace(line)
		if exec, ok := strings.CutPrefix(line, "ExecStart="); ok {
			program = strings.TrimSuffix(exec, " internal daemon")
		}
		if set, ok := strings.CutPrefix(line, "Environment="); ok {
			env = append(env, strings.Trim(set, `"`))
		}
	}
	cmd := exec.Command(program, "internal", "daemon")
	if s.crash || s.crashes > 0 {
		s.crashes--
		cmd = exec.Command("/bin/sh", "-c", "exit 1")
	}
	if s.hang {
		cmd = exec.Command("/bin/sh", "-c", "trap '' TERM; for i in 1 2 3; do sleep 1; done; exit 1")
	}
	cmd.Env, cmd.Stdout, cmd.Stderr = env, s.journal, s.journal
	go func() {
		if before != nil {
			before()
		}
		s.set(func() {
			if err := cmd.Start(); err != nil {
				s.t.Error(err)
				return
			}
			s.process = cmd.Process
		})
		go func() {
			buf := make([]byte, 64)
			if n, _ := ready.Read(buf); string(buf[:n]) == "READY=1" {
				found, _ := workbench.Look()
				s.set(func() { s.found = found; s.active, s.sub, s.job = "active", "running", false })
			}
		}()
		_ = cmd.Wait()
		_ = ready.Close()
		s.mu.Lock()
		unseen := s.noticeAfter
		s.mu.Unlock()
		time.Sleep(unseen)
		s.set(func() { s.ended(cmd.ProcessState.Sys().(syscall.WaitStatus)) })
	}()
}

func (s *systemd) ended(status syscall.WaitStatus) {
	s.process = nil
	s.code, s.status, s.result = 1, status.ExitStatus(), "success"
	if status.Signaled() {
		s.code, s.status, s.result = 2, int(status.Signal()), "signal"
		s.killed++
		s.mute = s.muteKilled
	} else if !slices.Contains([]int{0, 143}, s.status) {
		s.result = "exit-code"
	}
	stopping, again, hung := s.stopping, s.again, s.hang
	s.stopping, s.again = false, false
	switch {
	case hung:
		s.active, s.sub, s.result, s.job = "failed", "failed", "timeout", false
	case again:
		s.launch()
		// The restart job lasts until the daemon is ready or has failed.
		s.job = s.sub == "start"
	case stopping, s.code == 1 && s.status == 0:
		s.active, s.sub, s.job = "inactive", "dead", false
	case s.code == 1 && (s.status == 69 || s.status == 78):
		s.active, s.sub, s.job = "failed", "failed", false
	case s.starts == s.failAt:
		s.active, s.sub, s.job = "failed", "failed", false
	default:
		s.active, s.sub, s.job = "activating", "auto-restart", false
		time.AfterFunc(s.restartAfter, func() {
			s.set(func() {
				if s.sub == "auto-restart" {
					s.launch()
				}
			})
		})
	}
}

// await waits for the unit to reach a state.
func (s *systemd) await(t *testing.T, active string) {
	t.Helper()
	eventually(t, "the service to be "+active, func() bool {
		s.mu.Lock()
		defer s.mu.Unlock()
		return s.active == active && !s.job
	})
}
