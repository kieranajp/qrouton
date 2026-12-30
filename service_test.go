package main

import (
	"context"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/service"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
)

func (h *host) succeeds(t *testing.T, args ...string) string {
	t.Helper()
	out, err := h.run(args...)
	if err != nil {
		t.Fatalf("possess %v = %q, %v", args, out, err)
	}
	return out
}

func serving(t *testing.T) workbench.Discovery {
	t.Helper()
	d, err := workbench.Look()
	if err != nil || d.GRPC == "" {
		t.Fatalf("found %+v, %v", d, err)
	}
	return d
}

func (h *host) dies(t *testing.T, sig syscall.Signal) {
	t.Helper()
	pid := h.signal(t, sig)
	eventually(t, "the daemon to die", func() bool { return gone(pid) })
}

// startsAgent fails if the daemon at socket has stopped taking work.
func (h *host) startsAgent(t *testing.T, socket string) {
	t.Helper()
	h.runAgent(t, h.window(t, socket))
	launchedEnv(t, h.records, 0)
}

func asVersion(t *testing.T, name string) {
	t.Helper()
	previous := version
	t.Cleanup(func() { version = previous })
	version = name
}

// Catches a daemon whose exit code tells systemd to restart what should stay
// down, or to leave down what should come back.
func TestManagedDaemonExitCodesSayWhetherToRestart(t *testing.T) {
	h, _ := newManagedHost(t)
	run := func() *exec.Cmd {
		t.Helper()
		cmd := exec.Command(h.ports.bin, launch.InternalCommand, service.DaemonSubcommand)
		cmd.Env = os.Environ()
		if err := cmd.Start(); err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { _ = cmd.Process.Kill() })
		return cmd
	}
	ended := func(cmd *exec.Cmd, want int) {
		t.Helper()
		_ = cmd.Wait()
		if got := cmd.ProcessState.ExitCode(); got != want {
			t.Fatalf("the daemon exited with %d, want %d", got, want)
		}
	}
	up := func(cmd *exec.Cmd) {
		t.Helper()
		eventually(t, "the daemon to publish", func() bool { d, err := workbench.Look(); return err == nil && d.Managed })
	}

	for _, sig := range []syscall.Signal{syscall.SIGTERM, syscall.SIGINT} {
		cmd := run()
		up(cmd)
		if err := cmd.Process.Signal(sig); err != nil {
			t.Fatal(err)
		}
		ended(cmd, service.ExitTerminated)
		if !workbench.MarkedStopped() {
			t.Fatalf("%v left windows free to start a daemon", sig)
		}
	}

	stopped := run()
	up(stopped)
	if workbench.MarkedStopped() {
		t.Fatal("a daemon that published left the last one marked as stopped")
	}
	h.succeeds(t, possessStopName)
	ended(stopped, 0)

	h.succeeds(t)
	first := serving(t)
	ended(run(), service.ExitServing)
	if d := serving(t); d != first {
		t.Fatalf("a service start displaced %+v with %+v", first, d)
	}

	if err := os.WriteFile(config.Path(), []byte("{"), 0o644); err != nil {
		t.Fatal(err)
	}
	ended(run(), service.ExitConfig)
}

// Catches a daemon that systemd calls ready before anyone can find it, or that
// lets its agents answer systemd in its place.
func TestManagedDaemonIsPublishedBeforeItIsReady(t *testing.T) {
	h, s := newManagedHost(t)
	h.succeeds(t, possessEnableName)
	h.succeeds(t, possessStopName)
	s.await(t, "inactive")
	if err := service.Start(t.Context()); err != nil {
		t.Fatal(err)
	}
	d := serving(t)
	s.set(func() {
		if !s.found.Managed || s.found != d {
			t.Errorf("as systemd heard it was ready, the daemon was found as %+v, and later as %+v", s.found, d)
		}
	})
	h.runAgent(t, h.window(t, d.Socket))
	if env := launchedEnv(t, h.records, 0); slices.ContainsFunc(env, func(e string) bool { return strings.HasPrefix(e, notifySocketEnvVar+"=") }) {
		t.Fatal("an agent was given systemd's notification socket")
	}
}

// Catches a restart whose launcher returns to nothing, to the old daemon, or
// with its environment lost.
func TestManagedDaemonGivesWayToANewBuildThroughSystemd(t *testing.T) {
	h, s := newManagedHost(t)
	h.succeeds(t, possessEnableName)
	first := serving(t)
	s.told()
	s.set(func() { s.version = "2.0.0" })
	asVersion(t, "2.0.0")
	t.Setenv("QR_WHO", "newest")
	h.succeeds(t)
	next := serving(t)
	if !next.Managed || next.Socket == first.Socket || workbench.Answered(first.Socket) {
		t.Fatalf("after the handover %+v serves in place of %+v", next, first)
	}
	if status, err := workbench.Status(t.Context(), next.Socket); err != nil || status.Build != "2.0.0" {
		t.Fatalf("the new daemon is %+v, %v", status, err)
	}
	if told := s.told(); !slices.Contains(told, "restart") || slices.Index(told, "reset-failed") > slices.Index(told, "restart") {
		t.Fatalf("systemd was told %q", told)
	}
	h.runAgent(t, h.window(t, next.Socket))
	if env := launchedEnv(t, h.records, 0); !slices.Contains(env, "QR_WHO=newest") {
		t.Fatal("the launch's environment did not reach the daemon systemd started")
	}
}

// Catches a managed daemon that restarts under work, a ticket or a launcher
// that would be left with nothing, and one that takes no more work once it has
// failed to.
func TestManagedDaemonRefusesAHandoverItCannotFinish(t *testing.T) {
	broken := func(t *testing.T, _ *host, s *systemd) {
		body, err := os.ReadFile(s.unit)
		if err != nil {
			t.Fatal(err)
		}
		bin, _ := os.Executable()
		if err := os.WriteFile(s.unit, []byte(strings.ReplaceAll(string(body), bin, brokenBuild(t))), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	unitBinary := func(t *testing.T) string {
		state, err := service.Query(t.Context())
		if err != nil {
			t.Fatal(err)
		}
		return state.Binary
	}
	for name, tc := range map[string]struct {
		spoil func(t *testing.T, h *host, s *systemd)
		req   workbench.LaunchRequest
		note  string
	}{
		"a launcher that cannot wait": {req: workbench.LaunchRequest{}, note: olderBuildNotice},
		"another program":             {req: workbench.LaunchRequest{Waits: true, Bin: "/elsewhere/qrouton"}, note: "attached to it"},
		"a ticket nobody has claimed": {req: workbench.LaunchRequest{Waits: true}, note: olderBuildNotice, spoil: func(t *testing.T, h *host, _ *systemd) {
			if _, err := workbench.OpenTicket(t.Context(), serving(t).Socket, "https://linear.app/issue/LIF-2841", ""); err != nil {
				t.Fatal(err)
			}
		}},
		"a program that cannot start": {req: workbench.LaunchRequest{Waits: true}, note: errBuildUnfit.Error(), spoil: broken},
		"systemd refusing": {req: workbench.LaunchRequest{Waits: true}, note: "refused to restart", spoil: func(_ *testing.T, _ *host, s *systemd) {
			s.set(func() { s.refuse = "restart" })
		}},
	} {
		t.Run(name, func(t *testing.T) {
			h, s := newManagedHost(t)
			h.succeeds(t, possessEnableName)
			first := serving(t)
			if tc.spoil != nil {
				tc.spoil(t, h, s)
			}
			s.told()
			req := tc.req
			req.Build, req.Protocol, req.Env = "newer", api.ProtocolVersion, os.Environ()
			if req.Bin == "" {
				req.Bin = unitBinary(t)
			}
			answer, err := workbench.Launch(t.Context(), first.Socket, req)
			if err != nil || answer.Replaced || answer.Managed || !strings.Contains(strings.Join(answer.Notes, "\n"), tc.note) {
				t.Fatalf("the launch got %+v, %v", answer, err)
			}
			if d := serving(t); d != first {
				t.Fatalf("%+v gave way to %+v", first, d)
			}
			h.startsAgent(t, first.Socket)
			if status, err := workbench.Status(t.Context(), first.Socket); err != nil || !status.Working {
				t.Fatalf("after refusing, the daemon is %+v, %v", status, err)
			}
			if answer, err := workbench.Launch(t.Context(), first.Socket, workbench.LaunchRequest{Build: "newer", Bin: unitBinary(t), Env: os.Environ(), Waits: true}); err != nil || answer.Replaced {
				t.Fatalf("a daemon with an agent running answered %+v, %v", answer, err)
			}
			if told := s.told(); slices.Contains(told, "start") || slices.Contains(told, "stop") || tc.note != "refused to restart" && slices.Contains(told, "restart") {
				t.Fatalf("systemd was told %q", told)
			}
		})
	}
}

// Catches saved settings that a managed daemon applies by starting a detached one.
func TestManagedDaemonTakesUpSavedRootsThroughSystemd(t *testing.T) {
	h, s := newManagedHost(t)
	h.succeeds(t, possessEnableName)
	first := serving(t)
	h.save(t, &config.Config{Root: t.TempDir(), Welcomed: true})
	s.told()
	h.succeeds(t)
	if next := serving(t); !next.Managed || next.Socket == first.Socket {
		t.Fatalf("after the change %+v serves", next)
	}
	if told := s.told(); !slices.Contains(told, "restart") {
		t.Fatalf("systemd was told %q", told)
	}
}

// Catches a possess that starts a detached daemon beside the service, uses a
// service meant for something else, or never says why it did not.
func TestPossessUsesTheServiceOnlyWhenItIsOnAndMeantForThis(t *testing.T) {
	for name, tc := range map[string]struct {
		lay     func(t *testing.T, h *host, s *systemd)
		managed bool
		says    string
	}{
		"never enabled": {lay: func(*testing.T, *host, *systemd) {}},
		"enabled":       {managed: true, says: service.JournalCommand, lay: enabledAndStopped},
		"disabled": {says: serviceOffNote, lay: func(t *testing.T, h *host, s *systemd) {
			enabledAndStopped(t, h, s)
			h.succeeds(t, possessDisableName)
		}},
		"masked": {says: serviceMaskedNote, lay: func(t *testing.T, h *host, s *systemd) {
			enabledAndStopped(t, h, s)
			s.set(func() { s.masked = true })
		}},
		"somebody else's": {says: serviceForeignNote, lay: func(t *testing.T, h *host, s *systemd) {
			enabledAndStopped(t, h, s)
			if err := os.WriteFile(s.unit, []byte("[Service]\nExecStart=/bin/true\n"), 0o644); err != nil {
				t.Fatal(err)
			}
		}},
		"somebody else's, until systemd reads qrouton's": {says: serviceForeignNote, lay: func(t *testing.T, h *host, s *systemd) {
			enabledAndStopped(t, h, s)
			s.set(func() { s.loaded = "[Service]\nExecStart=/bin/true\n" })
		}},
		"another program": {says: "/elsewhere/qrouton", lay: func(t *testing.T, h *host, s *systemd) {
			enabledAndStopped(t, h, s)
			if err := service.Enable(t.Context(), "/elsewhere/qrouton"); err != nil {
				t.Fatal(err)
			}
		}},
		"another config folder": {says: serviceOtherFoldersNote, lay: func(t *testing.T, h *host, s *systemd) {
			enabledAndStopped(t, h, s)
			t.Setenv("XDG_CONFIG_HOME", t.TempDir())
			h.save(t, &config.Config{Root: h.root, Welcomed: true})
		}},
		"an overridden root": {says: serviceOtherFoldersNote, lay: func(t *testing.T, h *host, s *systemd) {
			enabledAndStopped(t, h, s)
			t.Setenv("QROUTON_ROOT", t.TempDir())
		}},
		"no user manager": {lay: func(t *testing.T, h *host, s *systemd) {
			enabledAndStopped(t, h, s)
			h.tool(t, "systemctl", "exit 1")
		}},
		"too many crashes": {managed: true, lay: func(t *testing.T, h *host, s *systemd) {
			enabledAndStopped(t, h, s)
			s.set(func() { s.active, s.sub, s.result, s.starts = "failed", "failed", "start-limit-hit", crashLimit })
		}},
	} {
		t.Run(name, func(t *testing.T) {
			h, s := newManagedHost(t)
			tc.lay(t, h, s)
			s.told()
			out := h.succeeds(t)
			if d := serving(t); d.Managed != tc.managed {
				t.Fatalf("possess left %+v running", d)
			}
			if !strings.Contains(out, tc.says) || !tc.managed && !strings.Contains(out, ".log") {
				t.Fatalf("possess said %q, want %q", out, tc.says)
			}
			if told := s.told(); slices.Contains(told, "start") != tc.managed {
				t.Fatalf("systemd was told %q", told)
			}
		})
	}
}

func enabledAndStopped(t *testing.T, h *host, s *systemd) {
	t.Helper()
	s.mu.Lock()
	active := s.active
	s.mu.Unlock()
	if active != "inactive" {
		h.succeeds(t, possessStopName)
		s.await(t, "inactive")
		return
	}
	if err := service.Enable(t.Context(), h.ports.bin); err != nil {
		t.Fatal(err)
	}
	if err := recordServiceChoice(); err != nil {
		t.Fatal(err)
	}
	if err := workbench.MarkStopped(); err != nil {
		t.Fatal(err)
	}
}

// Catches a possess that hides why the service failed, or covers it up with a
// detached daemon.
func TestPossessSaysWhyTheServiceDidNotStart(t *testing.T) {
	h, s := newManagedHost(t)
	enabledAndStopped(t, h, s)
	// The daemon finds a config that possess did not, as it would after an edit.
	good, err := os.ReadFile(config.Path())
	if err != nil {
		t.Fatal(err)
	}
	s.set(func() {
		s.before = func() { _ = os.WriteFile(config.Path(), []byte("{"), 0o644) }
	})
	_, err = h.run()
	if !errors.Is(err, errServiceDown) || !strings.Contains(err.Error(), "config.json") || !strings.Contains(err.Error(), service.JournalCommand) {
		t.Fatalf("possess = %v", err)
	}
	if d, _ := workbench.Look(); d.Socket != "" {
		t.Fatalf("possess covered the failure up with %+v", d)
	}
	if out, _ := h.run(possessStatusName); !strings.Contains(out, "config.json cannot be used") || !strings.Contains(out, statusServiceOn) {
		t.Fatalf("status = %q", out)
	}
	s.set(func() { s.before = nil })
	if err := os.WriteFile(config.Path(), good, 0o644); err != nil {
		t.Fatal(err)
	}
	h.succeeds(t)
	if d := serving(t); !d.Managed {
		t.Fatalf("a second possess left %+v", d)
	}
}

// Catches a possess that gives up as systemd is about to succeed.
func TestPossessWaitsOutARetry(t *testing.T) {
	h, s := newManagedHost(t)
	enabledAndStopped(t, h, s)
	s.set(func() { s.crashes = 2 })
	t.Setenv("QR_WHO", "terminal")
	h.succeeds(t)
	d := serving(t)
	if !d.Managed {
		t.Fatalf("possess left %+v", d)
	}
	h.runAgent(t, h.window(t, d.Socket))
	if env := launchedEnv(t, h.records, 0); !slices.Contains(env, "QR_WHO=terminal") {
		t.Fatal("the environment did not reach the daemon systemd retried")
	}
}

// Catches a slow systemd taken for a machine without one, which would start a
// rival to the service.
func TestDesktopLaunchWaitsForASlowSystemd(t *testing.T) {
	t.Cleanup(service.SetCommandTimeoutForTest(300 * time.Millisecond))
	h, s := newManagedHost(t)
	h.succeeds(t, possessEnableName)
	first := serving(t)
	s.set(func() { s.restartAfter = 1200 * time.Millisecond })
	h.dies(t, syscall.SIGKILL)
	s.set(func() { s.mute = 2 })
	if err := opened(t); err != nil {
		t.Fatal(err)
	}
	if d := serving(t); !d.Managed || d.Socket == first.Socket {
		t.Fatalf("the launch left %+v", d)
	}
}

// Catches a possess that calls a failed start a failure when the service only
// gave way to a daemon that is there to be used.
func TestPossessUsesTheDaemonTheServiceGaveWayTo(t *testing.T) {
	h, s := newManagedHost(t)
	enabledAndStopped(t, h, s)
	s.set(func() {
		s.before = func() {
			spec, err := freshDaemon()
			if err == nil {
				err = launch.Detach(t.Context(), launch.WorkbenchArgv(h.ports.bin, spec), h.ports.env, spec.Socket, workbenchLog(spec))
			}
			if err != nil {
				t.Error(err)
			}
		}
	})
	if out := h.succeeds(t); !strings.Contains(out, serviceLaterText) {
		t.Fatalf("possess = %q", out)
	}
	if d := serving(t); d.Managed {
		t.Fatalf("the service displaced a daemon: %+v", d)
	}
}

// Catches an idle daemon left outside the service, one moved with its
// environment or ticket lost, and one moved from under an agent.
func TestServiceTakesOverOnlyAnIdleDaemon(t *testing.T) {
	const ticket = "https://linear.app/issue/LIF-2841"
	h, _ := newManagedHost(t)
	h.start(t)
	first := serving(t)
	if _, err := workbench.OpenTicket(t.Context(), first.Socket, ticket, "fix it"); err != nil {
		t.Fatal(err)
	}
	t.Setenv("QR_WHO", "terminal")
	notes, err := os.Create(filepath.Join(t.TempDir(), "notes"))
	if err != nil {
		t.Fatal(err)
	}
	terminal := os.Stderr
	os.Stderr = notes
	out, err := h.run(possessEnableName)
	os.Stderr = terminal
	if err != nil || !strings.Contains(out, serviceEnabledText) || strings.Contains(out, serviceLaterText) {
		t.Fatalf("enable = %q, %v", out, err)
	}
	if said, _ := os.ReadFile(notes.Name()); strings.Contains(string(said), ticketLostNotice) {
		t.Fatal("a ticket that arrived was reported lost")
	}
	next := serving(t)
	if !next.Managed || next.Socket == first.Socket {
		t.Fatalf("enabling left %+v running", next)
	}
	eventually(t, "the old daemon to go", func() bool { return !workbench.Answered(first.Socket) })
	if pending := pendingTicket(t, h.window(t, next.Socket)); pending != ticket {
		t.Fatalf("the daemon that took over holds the ticket %q", pending)
	}
	h.runAgent(t, h.window(t, next.Socket))
	if env := launchedEnv(t, h.records, 0); !slices.Contains(env, "QR_WHO=terminal") {
		t.Fatal("the environment did not reach the daemon that took over")
	}

	busy, _ := newManagedHost(t)
	busy.start(t)
	first = serving(t)
	busy.startsAgent(t, first.Socket)
	agent := agentPID(t)
	if out := busy.succeeds(t, possessEnableName); !strings.Contains(out, serviceLaterText) {
		t.Fatalf("enabling over a running agent = %q", out)
	}
	if d := serving(t); d != first || gone(agent) {
		t.Fatalf("enabling over a running agent left %+v, agent gone %v", d, gone(agent))
	}
}

// Catches a failed move that leaves no daemon, one that takes no more work, one
// the service can still displace, or a failure to blame for its end.
func TestServiceThatFailsToTakeOverLeavesTheDaemonServing(t *testing.T) {
	t.Setenv(moveWaitEnvVar, "500ms")
	for name, spoil := range map[string]func(s *systemd){
		"hung":                    func(s *systemd) { s.hang = true },
		"refused":                 func(s *systemd) { s.refuse = "start" },
		"crashing":                func(s *systemd) { s.crash = true },
		"crashing past the limit": func(s *systemd) { s.crash, s.failAt = true, 1 },
	} {
		t.Run(name, func(t *testing.T) {
			h, s := newManagedHost(t)
			h.start(t)
			first := serving(t)
			s.set(func() { spoil(s) })
			if out := h.succeeds(t, possessEnableName); !strings.Contains(out, serviceLaterText) {
				t.Fatalf("enable = %q", out)
			}
			if d := serving(t); d != first {
				t.Fatalf("after the failed move %+v serves, want %+v", d, first)
			}
			s.set(func() { s.refuse, s.crash, s.failAt, s.hang = "", false, 0, false })
			var state service.State
			eventually(t, "the failed move to be forgotten", func() bool {
				state, _ = service.Query(t.Context())
				return state.Active == "inactive" && state.Result == "success"
			})
			if err := service.Start(t.Context()); err == nil {
				t.Fatal("the service displaced the daemon it had failed to take over from")
			}
			if d := serving(t); d != first {
				t.Fatalf("a later service start left %+v serving", d)
			}
			h.startsAgent(t, first.Socket)
			h.dies(t, syscall.SIGKILL)
			if d := h.start(t); d == first.Socket {
				t.Fatal("no daemon was revived")
			}
		})
	}
}

// Catches a ticket that is lost in a move without a word to the launcher, and a
// loss from an earlier move reported again.
func TestServiceMoveSaysWhenATicketIsLost(t *testing.T) {
	if !service.Supported {
		t.Skip("no systemd here")
	}
	for _, waiting := range []bool{true, false} {
		t.Run(fmt.Sprintf("a ticket waiting %v", waiting), func(t *testing.T) {
			d, _ := presented(t, launch.WorkbenchSpec{})
			if waiting {
				if _, err := workbench.OpenTicket(t.Context(), d.ports.spec.Socket, "https://linear.app/issue/LIF-2841", ""); err != nil {
					t.Fatal(err)
				}
			} else {
				d.ticketLost = true
			}
			// The start is over once a daemon that takes no tickets has published.
			dir := t.TempDir()
			began, over := filepath.Join(dir, "began"), filepath.Join(dir, "over")
			fake := filepath.Join(dir, "systemctl")
			script := fmt.Sprintf("#!/bin/sh\n[ \"$2\" = start ] || exit 0\ntouch %q\nwhile [ ! -e %q ]; do sleep 0.05; done\n", began, over)
			if err := os.WriteFile(fake, []byte(script), 0o755); err != nil {
				t.Fatal(err)
			}
			t.Setenv(service.FakeSystemctlEnvVar, fake)
			answered := make(chan workbench.LaunchAnswer, 1)
			go func() {
				answer, _ := d.launched(workbench.LaunchRequest{Build: d.build, Env: os.Environ(), Interactive: true, Move: true})
				answered <- answer
			}()
			eventually(t, "the service to start", func() bool { _, err := os.Stat(began); return err == nil })
			serveOldDaemon(t)
			if err := os.WriteFile(over, nil, 0o644); err != nil {
				t.Fatal(err)
			}
			if answer := <-answered; !answer.Replaced || slices.Contains(answer.Notes, ticketLostNotice) != waiting {
				t.Fatalf("the launch got %+v", answer)
			}
		})
	}
}

// opensTab enables the service and opens a shell tab in its daemon that runs
// atStop when it is told to go. The daemon waits a few seconds for it to.
func (h *host) opensTab(t *testing.T, atStop string) {
	t.Helper()
	up := filepath.Join(t.TempDir(), "up")
	t.Setenv("SHELL", h.tool(t, "tab-shell", fmt.Sprintf("trap '%s' HUP INT TERM\necho > %q\nfor i in $(seq 30); do sleep 1 & wait $!; done", atStop, up)))
	h.succeeds(t, possessEnableName)
	conn := h.window(t, serving(t).Socket)
	h.runAgent(t, conn)
	opened, err := qroutonv1.NewWindowServiceClient(conn).OpenShell(t.Context(), &qroutonv1.WindowServiceOpenShellRequest{Session: "octopus"})
	if err != nil {
		t.Fatal(err)
	}
	terminals := qroutonv1.NewTerminalServiceClient(conn)
	attached, err := terminals.Attach(t.Context(), &qroutonv1.AttachRequest{TerminalId: opened.GetWindowId()})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := terminals.AcquireControl(t.Context(), &qroutonv1.AcquireControlRequest{TerminalId: opened.GetWindowId(), Lifetime: attached.GetLifetime(),
		Size: &qroutonv1.TerminalSize{Cols: 80, Rows: 24}}); err != nil {
		t.Fatal(err)
	}
	eventually(t, "the tab to open", func() bool { return ran(up) == 1 })
}

// Catches a daemon that crashes while stopping being brought back by systemd,
// even by one too slow to say that it is about to, or one already back.
func TestStopKeepsDownADaemonThatCrashesStopping(t *testing.T) {
	t.Cleanup(service.SetCommandTimeoutForTest(300 * time.Millisecond))
	for name, tc := range map[string]struct {
		lay  func(s *systemd)
		wait time.Duration
	}{
		"about to restart":  {lay: func(s *systemd) { s.restartAfter = time.Hour }, wait: 250 * time.Millisecond},
		"already restarted": {lay: func(s *systemd) { s.restartAfter = time.Millisecond }, wait: 300 * time.Millisecond},
		"slow to answer":    {lay: func(s *systemd) { s.restartAfter, s.muteKilled = 400*time.Millisecond, 1 }, wait: 600 * time.Millisecond},
	} {
		t.Run(name, func(t *testing.T) {
			h, s := newManagedHost(t)
			// The tab ends the daemon as the daemon waits for it to go.
			daemon := filepath.Join(t.TempDir(), "daemon")
			h.opensTab(t, fmt.Sprintf("kill -KILL $(cat %q); exit", daemon))
			if err := os.WriteFile(daemon, fmt.Append(nil, h.pid(t)), 0o644); err != nil {
				t.Fatal(err)
			}
			s.set(func() { tc.lay(s) })
			out, err := h.run(possessStopName, "--"+forceFlag)
			if err != nil || !strings.Contains(out, stoppedText) {
				t.Fatalf("stop = %q, %v", out, err)
			}
			s.set(func() {
				if s.killed == 0 {
					t.Error("the daemon got away before it could crash")
				}
			})
			time.Sleep(tc.wait)
			state, err := service.Query(t.Context())
			if d, _ := workbench.Look(); err != nil || state.Moving() || state.Running() || d.Socket != "" || !workbench.MarkedStopped() {
				t.Fatalf("after the stop the service is %+v, %v, with %+v serving", state, err, d)
			}
		})
	}
}

// Catches a stop that gives up on a daemon that crashed as it was asked, which
// systemd then brings back, or that acts on a daemon it does not run.
func TestStopKeepsDownADaemonThatCrashesFirst(t *testing.T) {
	for name, tc := range map[string]struct {
		managed bool
		// after is the look at the daemon that its crash follows. With a service to
		// wait for there are two, and the request follows the last.
		after int
	}{
		"between the looks":  {managed: true, after: 1},
		"before the request": {managed: true, after: 2},
		"with no service":    {after: 1},
	} {
		t.Run(name, func(t *testing.T) {
			h, s := newManagedHost(t)
			h.start(t)
			if tc.managed {
				h.succeeds(t, possessEnableName)
			}
			s.set(func() { s.restartAfter = 200 * time.Millisecond })
			s.told()
			previous, looks := discoverProcess, 0
			discoverProcess = func() workbench.Discovery {
				d := previous()
				if looks++; looks == tc.after {
					h.dies(t, syscall.SIGKILL)
				}
				return d
			}
			_, err := h.run(possessStopName)
			discoverProcess = previous
			if (err == nil) != tc.managed {
				t.Fatalf("stop = %v", err)
			}
			if told := s.told(); slices.Contains(told, "stop") != tc.managed {
				t.Fatalf("systemd was told %q", told)
			}
			time.Sleep(400 * time.Millisecond)
			if d, _ := workbench.Look(); d.Socket != "" {
				t.Fatalf("after the stop %+v serves", d)
			}
		})
	}
}

// Catches a stop that calls a linked service's daemon gone while systemd is about
// to bring it back.
func TestStopEndsALinkedServiceThatIsRestarting(t *testing.T) {
	t.Cleanup(service.SetCommandTimeoutForTest(300 * time.Millisecond))
	h, s := newManagedHost(t)
	h.succeeds(t, possessEnableName)
	linked := s.unit + ".away"
	if err := errors.Join(os.Rename(s.unit, linked), os.Symlink(linked, s.unit)); err != nil {
		t.Fatal(err)
	}
	s.set(func() { s.restartAfter = time.Hour })
	h.dies(t, syscall.SIGKILL)
	eventually(t, "systemd to plan a restart", func() bool { state, err := service.Query(t.Context()); return err == nil && state.Restarting() })
	// systemd is slow to answer whatever is asked after a look for the daemon.
	previous := discoverProcess
	discoverProcess = func() workbench.Discovery { s.set(func() { s.mute = 1 }); return previous() }
	out := h.succeeds(t, possessStopName)
	discoverProcess = previous
	if !strings.Contains(out, serviceRestartCancelled) {
		t.Fatalf("stop = %q", out)
	}
	s.set(func() { s.mute = 0 })
	time.Sleep(300 * time.Millisecond)
	if d, _ := workbench.Look(); d.Socket != "" || !workbench.MarkedStopped() {
		t.Fatalf("after the stop %+v serves", d)
	}
}

// Catches a stop that acts on somebody else's service, or says that it did,
// because its unit is a link, is masked or has a file that says something else.
func TestStopGoesByTheUnitSystemdHolds(t *testing.T) {
	const theirs = "[Service]\nExecStart=/bin/sleep 1000\n"
	previous := foreignWait
	t.Cleanup(func() { foreignWait = previous })
	foreignWait = 300 * time.Millisecond
	replace := func(t *testing.T, path, body string) {
		t.Helper()
		if err := errors.Join(os.WriteFile(path, []byte(body), 0o644), os.Chtimes(path, time.Time{}, time.Now().Add(time.Minute))); err != nil {
			t.Fatal(err)
		}
	}
	remove := func(t *testing.T, path string) {
		t.Helper()
		if err := os.Remove(path); err != nil {
			t.Fatal(err)
		}
	}
	for name, tc := range map[string]struct {
		// ours says qrouton wrote what systemd loads, and unmarked that its first
		// line was taken out. regular puts it at the unit's own name.
		ours, unmarked, regular bool
		// change happens to the file, at its own name, once systemd has loaded it.
		change func(t *testing.T, target, ours string)
		masked bool
		stops  bool
		// awaited is qrouton's own service, whose daemon a stop would wait to see.
		awaited bool
	}{
		"a link to theirs":                       {},
		"a link to theirs, now gone":             {change: func(t *testing.T, target, _ string) { remove(t, target) }},
		"a link to theirs, now qrouton's":        {change: func(t *testing.T, target, ours string) { replace(t, target, ours) }},
		"a link to theirs that runs the daemon":  {ours: true, unmarked: true},
		"a link to theirs, masked":               {masked: true},
		"theirs, now gone":                       {regular: true, change: func(t *testing.T, target, _ string) { remove(t, target) }},
		"theirs, now qrouton's":                  {regular: true, change: func(t *testing.T, target, ours string) { replace(t, target, ours) }},
		"a link to qrouton's":                    {ours: true, stops: true},
		"a link to qrouton's, now gone":          {ours: true, stops: true, change: func(t *testing.T, target, _ string) { remove(t, target) }},
		"a link to qrouton's, now theirs":        {ours: true, stops: true, change: func(t *testing.T, target, _ string) { replace(t, target, theirs) }},
		"qrouton's, now gone":                    {ours: true, regular: true, stops: true, awaited: true, change: func(t *testing.T, target, _ string) { remove(t, target) }},
		"qrouton's, replaced and yet to be read": {ours: true, regular: true, stops: true, change: func(t *testing.T, target, _ string) { replace(t, target, theirs) }},
	} {
		for _, state := range [][2]string{{"active", "running"}, {"activating", "auto-restart"}} {
			if tc.awaited && state[0] == "active" {
				continue
			}
			t.Run(name+" "+state[1], func(t *testing.T) {
				h, s := newManagedHost(t)
				enabledAndStopped(t, h, s)
				ours, err := os.ReadFile(s.unit)
				if err != nil {
					t.Fatal(err)
				}
				body := theirs
				if tc.ours {
					body = string(ours)
				}
				if tc.unmarked {
					_, body, _ = strings.Cut(body, "\n")
				}
				target := s.unit
				if !tc.regular {
					target += ".away"
					remove(t, s.unit)
					if err := os.Symlink(target, s.unit); err != nil {
						t.Fatal(err)
					}
				}
				if err := os.WriteFile(target, []byte(body), 0o644); err != nil {
					t.Fatal(err)
				}
				s.set(func() { s.loaded = ""; s.load(); s.active, s.sub, s.masked = state[0], state[1], tc.masked })
				if tc.change != nil {
					tc.change(t, target, string(ours))
				}
				s.told()
				out := h.succeeds(t, possessStopName)
				told := s.told()
				if slices.Contains(told, "stop") != tc.stops || !tc.stops && len(told) != 0 {
					t.Fatalf("systemd was told %q", told)
				}
				if tc.stops && (!strings.Contains(out, serviceRestartCancelled) || strings.Contains(out, serviceLeftNote)) ||
					!tc.stops && (!strings.Contains(out, nothingToStop) || !strings.Contains(out, serviceLeftNote) || strings.Contains(out, serviceRestartCancelled)) {
					t.Fatalf("stop = %q", out)
				}
			})
		}
	}
}

// Catches a stop that asks systemd to end a service it cannot place once its
// daemon has gone, or that hides the daemon systemd is about to start.
func TestStopLeavesAServiceItCannotPlaceToEndByItself(t *testing.T) {
	previous := foreignWait
	t.Cleanup(func() { foreignWait = previous })
	foreignWait = 400 * time.Millisecond
	for name, tc := range map[string]struct {
		masked, crashes, left bool
	}{
		"theirs":              {},
		"theirs that crashes": {crashes: true, left: true},
		"masked":              {masked: true},
	} {
		t.Run(name, func(t *testing.T) {
			h, s := newManagedHost(t)
			daemon := filepath.Join(t.TempDir(), "daemon")
			atStop := "exit"
			if tc.crashes {
				atStop = fmt.Sprintf("kill -KILL $(cat %q); exit", daemon)
			}
			h.opensTab(t, atStop)
			if err := os.WriteFile(daemon, fmt.Append(nil, h.pid(t)), 0o644); err != nil {
				t.Fatal(err)
			}
			if !tc.masked {
				body, err := os.ReadFile(s.unit)
				if err != nil {
					t.Fatal(err)
				}
				_, unmarked, _ := strings.Cut(string(body), "\n")
				away := s.unit + ".away"
				if err := errors.Join(os.Remove(s.unit), os.WriteFile(away, []byte(unmarked), 0o644), os.Symlink(away, s.unit)); err != nil {
					t.Fatal(err)
				}
				s.set(func() { s.loaded = ""; s.load() })
			}
			s.set(func() { s.masked, s.noticeAfter, s.restartAfter = tc.masked, 150*time.Millisecond, time.Hour })
			s.told()
			out := h.succeeds(t, possessStopName, "--"+forceFlag)
			if !strings.Contains(out, stoppedText) || strings.Contains(out, serviceLeftNote) != tc.left {
				t.Fatalf("stop = %q", out)
			}
			if told := s.told(); len(told) != 0 {
				t.Fatalf("systemd was told %q", told)
			}
		})
	}
}

// Catches a daemon that systemd stops leaving no mark, if another start took
// back the one it made as it was told.
func TestManagedDaemonMarksItsStopAsItGoes(t *testing.T) {
	h, s := newManagedHost(t)
	h.opensTab(t, "sleep 1.2; exit")
	pid := h.pid(t)
	if err := service.QueueStop(t.Context()); err != nil {
		t.Fatal(err)
	}
	eventually(t, "the daemon to mark that it was told to stop", workbench.MarkedStopped)
	if err := os.Remove(filepath.Join(filepath.Dir(h.descriptor()), "stopped")); err != nil {
		t.Fatal(err)
	}
	if gone(pid) {
		t.Fatal("the daemon had already gone")
	}
	s.await(t, "inactive")
	if !workbench.MarkedStopped() {
		t.Fatal("the daemon went without a mark")
	}
}

// Catches a stop that fails where there is no user manager, or that stops
// somebody else's service.
func TestStopLeavesOtherServicesAlone(t *testing.T) {
	h, s := newManagedHost(t)
	if err := errors.Join(os.MkdirAll(filepath.Dir(s.unit), 0o755), os.WriteFile(s.unit, []byte("[Service]\nExecStart=/bin/true\n"), 0o644)); err != nil {
		t.Fatal(err)
	}
	if err := endService(t.Context()); err != nil || slices.Contains(s.told(), "stop") {
		t.Fatalf("ending somebody else's service = %v", err)
	}
	h.tool(t, "systemctl", "exit 1")
	if err := endService(t.Context()); err != nil {
		t.Fatalf("with no user manager = %v", err)
	}
}

// Catches a managed daemon deleting the binary of the daemon it takes over from
// while that one may still have to carry on, or never deleting it.
func TestManagedDaemonPrunesOldBuildsOnlyOnceItHasLasted(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	previous := workbench.SetSocketRootForTest(filepath.Dir(fixtureSocket(t)))
	t.Cleanup(func() { workbench.SetSocketRootForTest(previous) })
	old := filepath.Join(childrenDir(), "old")
	if err := os.MkdirAll(old, 0o755); err != nil {
		t.Fatal(err)
	}
	there := func() bool { _, err := os.Stat(old); return err == nil }
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true}
	d := newDaemon(workbenchPorts{cfg: cfg, spec: launch.WorkbenchSpec{Socket: socket}})
	d.managed, d.restoreEvery = true, 300*time.Millisecond
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	var kept []bool
	err = d.serve(ctx, core.Options{Root: cfg.Root, Config: cfg, Launcher: d.ports}, func(string, func() error) error { return nil }, func(string) error {
		// Each check restores the descriptor after any pruning. The first finds none.
		if kept = append(kept, there()); len(kept) == 1 {
			return workbench.PublishManaged(socket)
		}
		cancel()
		return nil
	})
	if err != nil || !slices.Equal(kept, []bool{true, false}) {
		t.Fatalf("the old build's copy was there at each check: %v, %v", kept, err)
	}
}

// Catches a service enabled over settings it cannot carry, or without the
// checks that would have stopped it, and a choice that is not remembered.
func TestServiceIsEnabledOnlyWhereItCouldWork(t *testing.T) {
	h, s := newManagedHost(t)
	choice := filepath.Join(filepath.Dir(config.Path()), serviceChoiceName)
	refused := func(want error) {
		t.Helper()
		if _, err := h.run(possessEnableName); !errors.Is(err, want) {
			t.Fatalf("enable = %v, want %v", err, want)
		}
		if _, err := os.Stat(s.unit); !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("a refused enable wrote a unit: %v", err)
		}
		if _, err := os.Stat(choice); !errors.Is(err, os.ErrNotExist) {
			t.Fatalf("a refused enable was remembered: %v", err)
		}
	}
	for _, name := range []string{"QROUTON_ROOT", "QROUTON_ORGS"} {
		t.Setenv(name, "/somewhere")
		refused(errServiceOverrides)
		t.Setenv(name, "")
	}
	good, _ := os.ReadFile(config.Path())
	_ = os.WriteFile(config.Path(), []byte("{"), 0o644)
	refused(errNotPossessed)
	_ = os.WriteFile(config.Path(), good, 0o644)

	h.tool(t, "loginctl", "echo no")
	h.loginShell(t, "exit 1")
	h.succeeds(t, possessEnableName)
	if _, err := os.Stat(choice); err != nil {
		t.Fatalf("turning the service on was not remembered: %v", err)
	}
	if err := os.Remove(choice); err != nil {
		t.Fatal(err)
	}
	first := serving(t)
	h.succeeds(t, possessDisableName)
	if _, err := os.Stat(choice); err != nil {
		t.Fatalf("turning the service off was not remembered: %v", err)
	}
	if d := serving(t); d != first {
		t.Fatalf("disabling left %+v running", d)
	}
	state, err := service.Query(t.Context())
	if err != nil || state.Enabled {
		t.Fatalf("after disabling the service is %+v, %v", state, err)
	}
}

// Catches a status that misreports the service, or changes it.
func TestPossessStatusDescribesTheService(t *testing.T) {
	h, s := newManagedHost(t)
	expect := func(wants ...string) {
		t.Helper()
		s.told()
		out, _ := h.run(possessStatusName)
		for _, want := range wants {
			if !strings.Contains(out, want) {
				t.Errorf("status = %q, want %q", out, want)
			}
		}
		if told := s.told(); len(told) != 0 {
			t.Errorf("status told systemd to %q", told)
		}
	}
	expect(statusServiceNone)
	h.start(t)
	h.startsAgent(t, serving(t).Socket)
	h.succeeds(t, possessEnableName)
	expect(fmt.Sprintf(statusServiceFormat, statusServiceOn, h.ports.bin), fmt.Sprintf(statusServiceDaemon, statusNo))
	h.succeeds(t, possessStopName, "--"+forceFlag)
	h.succeeds(t)
	expect(fmt.Sprintf(statusServiceDaemon, statusYes))
	h.succeeds(t, possessDisableName)
	expect(fmt.Sprintf(statusServiceFormat, statusServiceOff, h.ports.bin))
	s.set(func() { s.masked = true })
	expect(statusServiceMasked)
	held := ""
	s.set(func() { s.masked, held, s.loaded = false, s.loaded, "[Service]\nExecStart=/bin/true\n" })
	expect(statusServiceForeign)
	s.set(func() { s.loaded = held })
	linked := s.unit + ".away"
	if err := errors.Join(os.Rename(s.unit, linked), os.Symlink(linked, s.unit)); err != nil {
		t.Fatal(err)
	}
	expect(statusServiceLinked)
	h.tool(t, "systemctl", "exit 1")
	expect(statusServiceNoManager)
}

// Catches a stop that systemd undoes, one that misses a daemon on its way up,
// and windows left free to start another.
func TestStopLeavesTheServiceDown(t *testing.T) {
	for name, tc := range map[string]struct {
		lay  func(t *testing.T, h *host, s *systemd)
		says string
	}{
		"serving": {says: stoppedText, lay: func(_ *testing.T, _ *host, s *systemd) {
			s.set(func() { s.noticeAfter = 200 * time.Millisecond })
		}},
		"waiting to restart": {says: serviceRestartCancelled, lay: func(t *testing.T, h *host, s *systemd) {
			s.set(func() { s.restartAfter = time.Hour })
			h.dies(t, syscall.SIGKILL)
		}},
		"starting": {says: stoppedText, lay: func(t *testing.T, h *host, s *systemd) {
			h.succeeds(t, possessStopName)
			s.await(t, "inactive")
			s.set(func() { s.before = func() { time.Sleep(300 * time.Millisecond) } })
			go func() { _ = service.Start(t.Context()) }()
			eventually(t, "the service to start", func() bool { state, err := service.Query(t.Context()); return err == nil && state.Moving() })
		}},
		"stopped": {says: nothingToStop, lay: func(t *testing.T, h *host, s *systemd) {
			h.succeeds(t, possessStopName)
			s.await(t, "inactive")
		}},
		"failed": {says: nothingToStop, lay: func(t *testing.T, h *host, s *systemd) {
			h.succeeds(t, possessStopName)
			s.await(t, "inactive")
			s.set(func() { s.active, s.sub, s.result = "failed", "failed", "start-limit-hit" })
		}},
	} {
		t.Run(name, func(t *testing.T) {
			h, s := newManagedHost(t)
			h.succeeds(t, possessEnableName)
			tc.lay(t, h, s)
			_ = os.Remove(filepath.Join(filepath.Dir(h.descriptor()), "stopped"))
			if out := h.succeeds(t, possessStopName); !strings.Contains(out, tc.says) {
				t.Fatalf("stop = %q, want %q", out, tc.says)
			}
			if state, err := service.Query(t.Context()); err != nil || state.Moving() || state.Running() {
				t.Fatalf("stop returned with the service %+v, %v", state, err)
			}
			if !workbench.MarkedStopped() {
				t.Fatal("windows may start another daemon")
			}
			time.Sleep(min(2*s.restartAfter, 400*time.Millisecond))
			if d, _ := workbench.Look(); d.Socket != "" || d.Legacy {
				t.Fatalf("after the stop %+v is running", d)
			}
			state, err := service.Query(t.Context())
			if err != nil || state.Moving() || state.Running() {
				t.Fatalf("after the stop the service is %+v, %v", state, err)
			}
		})
	}
}

// Catches a stop that ends work the service's daemon is doing.
func TestStopRefusesOverWorkInTheService(t *testing.T) {
	h, _ := newManagedHost(t)
	h.succeeds(t, possessEnableName)
	first := serving(t)
	h.startsAgent(t, first.Socket)
	if _, err := h.run(possessStopName); !errors.Is(err, errStopBusy) {
		t.Fatalf("stop = %v", err)
	}
	if d := serving(t); d != first || workbench.MarkedStopped() {
		t.Fatalf("a refused stop left %+v, marked %v", d, workbench.MarkedStopped())
	}
}

// Catches a window that starts a rival beside the service, undoes a stop, or
// hides why the service failed.
func TestRevivingFollowsTheService(t *testing.T) {
	for name, tc := range map[string]struct {
		lay     func(t *testing.T, h *host, s *systemd)
		managed bool
		fails   error
		says    string
	}{
		"a restart in progress": {managed: true, lay: func(t *testing.T, _ *host, s *systemd) {
			s.set(func() { s.before = func() { time.Sleep(300 * time.Millisecond) } })
			if err := service.Restart(t.Context()); err != nil {
				t.Fatal(err)
			}
		}},
		"a crash": {managed: true, lay: func(t *testing.T, h *host, _ *systemd) { h.dies(t, syscall.SIGKILL) }},
		"a crash systemd has yet to notice": {managed: true, lay: func(t *testing.T, h *host, s *systemd) {
			s.set(func() { s.noticeAfter = 300 * time.Millisecond })
			h.dies(t, syscall.SIGKILL)
			if state, err := service.Query(t.Context()); err != nil || !state.Running() {
				t.Fatalf("the service is %+v, %v, want active", state, err)
			}
		}},
		"a stray SIGTERM": {managed: true, lay: func(t *testing.T, h *host, _ *systemd) { h.dies(t, syscall.SIGTERM) }},
		"systemctl stop": {fails: api.ErrWorkbenchStopped, lay: func(t *testing.T, _ *host, _ *systemd) {
			if err := service.Stop(t.Context()); err != nil {
				t.Fatal(err)
			}
		}},
		"systemctl stop before the restart": {fails: api.ErrWorkbenchStopped, lay: func(t *testing.T, h *host, s *systemd) {
			s.set(func() { s.restartAfter = time.Hour })
			h.dies(t, syscall.SIGKILL)
			eventually(t, "systemd to plan a restart", func() bool { state, err := service.Query(t.Context()); return err == nil && state.Restarting() })
			if err := service.Stop(t.Context()); err != nil {
				t.Fatal(err)
			}
		}},
		"too many crashes": {fails: errServiceDown, says: "too many times", lay: func(t *testing.T, h *host, s *systemd) {
			s.set(func() { s.starts = crashLimit })
			h.dies(t, syscall.SIGKILL)
			s.await(t, "failed")
		}},
		"a stop and then a failure": {fails: errServiceDown, says: "config.json", lay: func(t *testing.T, h *host, s *systemd) {
			if err := os.WriteFile(config.Path(), []byte("{"), 0o644); err != nil {
				t.Fatal(err)
			}
			if err := service.Restart(t.Context()); err != nil {
				t.Fatal(err)
			}
			s.await(t, "failed")
			if !workbench.MarkedStopped() {
				t.Fatal("the daemon systemd ended left no mark")
			}
		}},
		"a service that gave way": {lay: func(t *testing.T, h *host, s *systemd) {
			enabledAndStopped(t, h, s)
			_ = os.Remove(filepath.Join(filepath.Dir(h.descriptor()), "stopped"))
			s.set(func() {
				s.active, s.sub, s.result, s.code, s.status = "failed", "failed", "exit-code", 1, service.ExitServing
			})
		}},
		"an old failure before a detached daemon": {lay: func(t *testing.T, h *host, s *systemd) {
			enabledAndStopped(t, h, s)
			s.set(func() { s.active, s.sub, s.result = "failed", "failed", "start-limit-hit" })
			if err := opened(t); err != nil {
				t.Fatal(err)
			}
			if d := serving(t); d.Managed {
				t.Fatalf("a desktop launch left %+v", d)
			}
			h.dies(t, syscall.SIGKILL)
		}},
	} {
		t.Run(name, func(t *testing.T) {
			h, s := newManagedHost(t)
			h.succeeds(t, possessEnableName)
			first := serving(t)
			tc.lay(t, h, s)
			s.told()
			socket, err := h.ports.Revive(t.Context())
			if told := s.told(); slices.Contains(told, "start") || slices.Contains(told, "restart") {
				t.Errorf("a window told systemd to %q", told)
			}
			if tc.fails != nil {
				if !errors.Is(err, tc.fails) || !strings.Contains(err.Error(), tc.says) {
					t.Fatalf("reviving = %q, %v", socket, err)
				}
				if d, _ := workbench.Look(); d.Socket != "" {
					t.Fatalf("a window started %+v", d)
				}
				return
			}
			if d := serving(t); err != nil || d.Socket != socket || d.Socket == first.Socket || d.Managed != tc.managed {
				t.Fatalf("reviving = %q, %v with %+v serving", socket, err, d)
			}
		})
	}
}

// opened launches the desktop with a window that never draws.
func opened(t *testing.T, args ...string) error {
	t.Helper()
	previous := detachProcess
	defer func() { detachProcess = previous }()
	detachProcess = func(spec launch.WorkbenchSpec, env []string) error {
		return detachWith(spec, env, func(string, launch.WorkbenchSpec, []string) error { return nil })
	}
	return launchDesktop(rootContext(t, args...), detachProcess)
}

// Catches a desktop launch at login that calls the starting service an old
// qrouton, or starts a second daemon beside it.
func TestDesktopLaunchWaitsForAServiceThatIsStarting(t *testing.T) {
	h, s := newManagedHost(t)
	enabledAndStopped(t, h, s)
	s.set(func() { s.before = func() { time.Sleep(300 * time.Millisecond) } })
	started := make(chan error, 1)
	go func() { started <- service.Start(t.Context()) }()
	eventually(t, "the service to start", func() bool { state, err := service.Query(t.Context()); return err == nil && state.Moving() })
	if err := errors.Join(opened(t), <-started); err != nil {
		t.Fatal(err)
	}
	if d := serving(t); !d.Managed {
		t.Fatalf("the launch left %+v serving", d)
	}
}

// Catches a daemon that a launcher starts beside the service taking over from it,
// or taking the ticket, an agent or the browser port before it gives way, and a
// launcher that then fails, or loses its environment or ticket.
func TestServiceThatStartsFirstKeepsTheEndpoint(t *testing.T) {
	const ticket = "https://linear.app/issue/LIF-2841"
	for name, tc := range map[string]struct {
		launch func(t *testing.T, h *host) error
		// pending is a ticket for no session, and shown one for a session.
		pending, shown, environment bool
	}{
		"a desktop with a new ticket":       {pending: true, launch: func(t *testing.T, _ *host) error { return opened(t, "--"+ticketFlag, ticket) }},
		"a desktop with a session's ticket": {shown: true, launch: func(t *testing.T, _ *host) error { return opened(t, "--"+ticketFlag, ticket) }},
		"possess":                           {environment: true, launch: func(_ *testing.T, h *host) error { _, err := h.run(); return err }},
		"a window": {launch: func(t *testing.T, h *host) error {
			h.ports.spec.Scoped = true
			socket, err := h.ports.Revive(t.Context())
			if d := serving(t); err == nil && d.Socket != socket {
				t.Errorf("the window was sent to %s, and %s serves", socket, d.Socket)
			}
			return err
		}},
	} {
		t.Run(name, func(t *testing.T) {
			h, s := newManagedHost(t)
			taken, err := net.Listen("tcp", "127.0.0.1:0")
			if err != nil {
				t.Fatal(err)
			}
			port := taken.Addr().(*net.TCPAddr).Port
			_ = taken.Close()
			h.save(t, &config.Config{Root: h.root, Welcomed: true, Launch: map[string][]string{"codex": {recordingRunner(t, h.records)}},
				BrowserStart: config.BrowserStart{Origins: []string{"http://localhost:5173"}, Port: port}})
			if tc.shown {
				if err := session.WriteManifest(filepath.Join(h.root, "octopus"), session.Manifest{Slug: "octopus", Mode: session.ModeAssistant, Runner: "codex", TicketURL: ticket}); err != nil {
					t.Fatal(err)
				}
			}
			enabledAndStopped(t, h, s)
			// possess starts a detached daemon only where the service is off.
			h.succeeds(t, possessDisableName)
			_ = os.Remove(filepath.Join(filepath.Dir(h.descriptor()), "stopped"))
			// The service starts once the launcher has looked and begun its own.
			began := filepath.Join(t.TempDir(), "began")
			h.tool(t, "systemd-run", fmt.Sprintf(`while [ "$1" != -- ]; do shift; done; shift
case "$*" in *--workbench-spec*) echo >> %q; "$%s" --user start qrouton.service || exit 1 ;; esac
exec "$@"`, began, service.FakeSystemctlEnvVar))
			s.told()
			t.Setenv("QR_WHO", "terminal")
			if err := tc.launch(t, h); err != nil {
				t.Fatal(err)
			}
			if n := ran(began); n != 1 {
				t.Fatalf("the launcher began %d daemons of its own", n)
			}
			d := serving(t)
			if !d.Managed {
				t.Fatalf("the service was displaced by %+v", d)
			}
			if told := s.told(); !slices.Equal(told, []string{"start"}) {
				t.Fatalf("systemd was told %q", told)
			}
			own := filepath.Dir(h.descriptor())
			sockets, _ := filepath.Glob(filepath.Join(own, "*.sock"))
			logs, _ := filepath.Glob(filepath.Join(own, "*.log"))
			if !slices.Contains(sockets, d.Socket) || len(sockets) != 1 && !tc.shown || len(logs) != 0 {
				t.Fatalf("the daemon that gave way left %q and %q", sockets, logs)
			}
			eventually(t, "the service to hold the browser port", func() bool {
				conn, err := net.Dial("tcp", fmt.Sprintf("127.0.0.1:%d", port))
				if err == nil {
					_ = conn.Close()
				}
				return err == nil
			})
			conn := h.window(t, d.Socket)
			if got := pendingTicket(t, conn); (got == ticket) != tc.pending {
				t.Fatalf("the service holds the ticket %q", got)
			}
			loaded := func() bool {
				snapshot, err := qroutonv1.NewEventServiceClient(conn).Snapshot(t.Context(), &qroutonv1.EventServiceSnapshotRequest{})
				return err == nil && slices.ContainsFunc(snapshot.GetChrome().GetSessions(), func(row *qroutonv1.SessionRow) bool { return row.GetTerminal() != "" })
			}
			if tc.shown {
				eventually(t, "the ticket's session to be shown", loaded)
			} else if loaded() {
				t.Fatal("a session was started that nobody asked for")
			}
			h.runAgent(t, conn)
			env := launchedEnv(t, h.records, 0)
			if slices.Contains(env, "QR_WHO=terminal") != tc.environment {
				t.Fatalf("the launch's environment reached the service: %v", !tc.environment)
			}
			if found, _ := filepath.Glob(filepath.Join(h.records, "launch-*")); len(found) != 1 {
				t.Fatalf("agents were started %d times", len(found))
			}
		})
	}
}

// Catches a launch that goes on losing for ever.
func TestServiceThatAlwaysStartsFirstEndsTheLaunch(t *testing.T) {
	h, _ := newManagedHost(t)
	began := filepath.Join(t.TempDir(), "began")
	h.tool(t, "systemd-run", fmt.Sprintf(`while [ "$1" != -- ]; do shift; done; shift
case "$*" in *--workbench-spec*) echo >> %q; exit %d ;; esac
exec "$@"`, began, service.ExitServing))
	if err := opened(t); !errors.Is(err, errOvertaken) || ran(began) != overtakenLimit+1 {
		t.Fatalf("the launch = %v, after %d daemons", err, ran(began))
	}
}

// Catches a launch, or a stop, that fails over a unit folder it has no use for.
func TestServiceFolderThatCannotBeReadStopsNothing(t *testing.T) {
	h, s := newManagedHost(t)
	if err := errors.Join(os.MkdirAll(filepath.Dir(filepath.Dir(s.unit)), 0o755), os.WriteFile(filepath.Dir(s.unit), nil, 0o644)); err != nil {
		t.Fatal(err)
	}
	if err := opened(t); err != nil {
		t.Fatal(err)
	}
	h.succeeds(t, possessStopName)
	h.succeeds(t)
	if _, err := h.run(possessEnableName); err == nil || serving(t).Managed {
		t.Fatalf("enabling a service there = %v", err)
	}
}

// Catches a daemon that systemd is told to stop as it starts publishing anyway,
// which would let a window undo the stop.
func TestServiceStoppedBeforeItServesStaysStopped(t *testing.T) {
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	previous := workbench.SetSocketRootForTest(filepath.Dir(fixtureSocket(t)))
	t.Cleanup(func() { workbench.SetSocketRootForTest(previous) })
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	if err := workbench.MarkStopped(); err != nil {
		t.Fatal(err)
	}
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true}
	d := newDaemon(workbenchPorts{cfg: cfg, spec: launch.WorkbenchSpec{Socket: socket}})
	err = d.serve(ctx, core.Options{Root: cfg.Root, Config: cfg, Launcher: d.ports}, workbench.ClaimManaged, workbench.RestoreManaged)
	if err != nil || workbench.Published(socket) || !workbench.MarkedStopped() {
		t.Fatalf("serving = %v, published %v, still marked %v", err, workbench.Published(socket), workbench.MarkedStopped())
	}
}

// Catches a launcher that loses to a service that then stops, and is left with
// nothing or with a window that undoes the stop.
func TestServiceThatStartsFirstAndStopsLeavesTheLaunchToGoOn(t *testing.T) {
	for _, window := range []bool{false, true} {
		h, s := newManagedHost(t)
		enabledAndStopped(t, h, s)
		_ = os.Remove(filepath.Join(filepath.Dir(h.descriptor()), "stopped"))
		began := filepath.Join(t.TempDir(), "began")
		h.tool(t, "systemd-run", fmt.Sprintf(`while [ "$1" != -- ]; do shift; done; shift
case "$*" in *--workbench-spec*) ;; *) exec "$@" ;; esac
echo >> %[1]q
[ "$(wc -l < %[1]q)" -eq 1 ] || exec "$@"
"$%[2]s" --user start qrouton.service
"$@"
code=$?
"$%[2]s" --user stop qrouton.service
exit $code`, began, service.FakeSystemctlEnvVar))
		var err error
		if window {
			h.ports.spec.Scoped = true
			_, err = h.ports.Revive(t.Context())
		} else {
			err = opened(t)
		}
		if window {
			if d, _ := workbench.Look(); !errors.Is(err, api.ErrWorkbenchStopped) || d.Socket != "" {
				t.Fatalf("a window after the stop = %v, with %+v serving", err, d)
			}
			continue
		}
		if err != nil {
			t.Fatal(err)
		}
		if d := serving(t); d.Managed || ran(began) != 2 {
			t.Fatalf("the launch left %+v after %d starts", d, ran(began))
		}
	}
}

// Catches a desktop launch that starts the service, which only possess may, or
// that is stopped by one that has failed.
func TestDesktopLaunchNeverStartsTheService(t *testing.T) {
	for _, active := range []string{"inactive", "failed"} {
		t.Run(active, func(t *testing.T) {
			h, s := newManagedHost(t)
			enabledAndStopped(t, h, s)
			s.set(func() { s.active = active })
			s.told()
			if err := opened(t); err != nil {
				t.Fatal(err)
			}
			if d := serving(t); d.Managed {
				t.Fatalf("a desktop launch left %+v", d)
			}
			told := s.told()
			if slices.Contains(told, "start") || slices.Contains(told, "enable") || slices.Contains(told, "reset-failed") != (active == "failed") {
				t.Fatalf("systemd was told %q", told)
			}
		})
	}
}

// Catches a desktop launch of a new build that returns before the service's
// daemon is back, or leaves the old one.
func TestDesktopLaunchWaitsOutAManagedHandover(t *testing.T) {
	h, s := newManagedHost(t)
	h.succeeds(t, possessEnableName)
	first := serving(t)
	s.set(func() { s.version, s.before = "2.0.0", func() { time.Sleep(300 * time.Millisecond) } })
	asVersion(t, "2.0.0")
	if err := opened(t); err != nil {
		t.Fatal(err)
	}
	if d := serving(t); !d.Managed || d.Socket == first.Socket {
		t.Fatalf("the launch left %+v", d)
	}
}

// Catches a wait on systemd with no end, or one that says nothing of where to look.
func TestDesktopLaunchGivesUpOnAServiceThatNeverSettles(t *testing.T) {
	h, s := newManagedHost(t)
	enabledAndStopped(t, h, s)
	s.set(func() { s.active, s.sub = "activating", "start-pre" })
	previous := serviceWait
	t.Cleanup(func() { serviceWait = previous })
	serviceWait = 500 * time.Millisecond
	if err := opened(t); !errors.Is(err, errServiceUnsettled) || !strings.Contains(err.Error(), service.JournalCommand) {
		t.Fatalf("a launch over a stuck service = %v", err)
	}
}

// Catches a restart that ends the old daemon before its launcher has the answer.
func TestManagedDaemonAnswersBeforeSystemdEndsIt(t *testing.T) {
	h, s := newManagedHost(t)
	h.succeeds(t, possessEnableName)
	// A daemon that did not wait would still win this race now and then.
	for _, build := range []string{"2.0.0", "3.0.0", "4.0.0", "5.0.0"} {
		first := serving(t)
		s.set(func() { s.version = build })
		answer, err := workbench.Launch(t.Context(), first.Socket, workbench.LaunchRequest{Build: build, Protocol: api.ProtocolVersion, Bin: h.ports.bin, Env: os.Environ(), Waits: true})
		if err != nil || !answer.Replaced || !answer.Managed {
			t.Fatalf("the launch of %s got %+v, %v", build, answer, err)
		}
		if err := service.Start(t.Context()); err != nil {
			t.Fatal(err)
		}
		if d := serving(t); d.Socket == first.Socket || workbench.Answered(first.Socket) {
			t.Fatalf("waiting for the restart returned with %+v serving", d)
		}
	}
}

// Catches the startup check passing a program that is not this command, or one
// that hangs holding up the daemon that asked.
func TestManagedStartupCheckIsStrict(t *testing.T) {
	previous := daemonCheckWait
	daemonCheckWait = 1500 * time.Millisecond
	t.Cleanup(func() { daemonCheckWait = previous })
	h, _ := newManagedHost(t)
	if err := checkBuild(h.ports.bin); err != nil {
		t.Fatalf("this build = %v", err)
	}
	for _, body := range []string{"echo fine", "exit 1", "exit 0"} {
		if err := checkBuild(h.tool(t, "candidate", body)); !errors.Is(err, errBuildUnfit) {
			t.Errorf("%q = %v", body, err)
		}
	}
	began := time.Now()
	if err := checkBuild(h.tool(t, "candidate", "sleep 60 & wait")); !errors.Is(err, errBuildUnfit) || time.Since(began) > 2*daemonCheckWait {
		t.Errorf("a program that hangs = %v after %v", err, time.Since(began))
	}
	if err := os.WriteFile(config.Path(), []byte("{"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := checkBuild(h.ports.bin); !errors.Is(err, errBuildUnfit) || !strings.Contains(err.Error(), "config.json") {
		t.Errorf("a config it cannot read = %v", err)
	}
}

// pendingTicket is what a window's new-session page would open on.
func pendingTicket(t *testing.T, conn grpc.ClientConnInterface) string {
	t.Helper()
	begun, err := qroutonv1.NewAssemblyServiceClient(conn).Begin(t.Context(), &qroutonv1.AssemblyServiceBeginRequest{})
	if err != nil {
		t.Fatal(err)
	}
	return begun.GetSeed().GetTicket()
}

// Catches a possess that turns the service on where one of its conditions does
// not hold, against an earlier choice, or more than once.
func TestPossessTurnsTheServiceOnOnlyWhereNobodyHasChosen(t *testing.T) {
	choose := func(t *testing.T) {
		t.Helper()
		if err := recordServiceChoice(); err != nil {
			t.Fatal(err)
		}
	}
	foreign := func(t *testing.T, s *systemd) {
		t.Helper()
		if err := errors.Join(os.MkdirAll(filepath.Dir(s.unit), 0o755), os.WriteFile(s.unit, []byte("[Service]\nExecStart=/bin/true\n"), 0o644)); err != nil {
			t.Fatal(err)
		}
	}
	for name, tc := range map[string]struct {
		lay func(t *testing.T, h *host, s *systemd)
		// on says the service ends up running the daemon, and chosen that a later
		// possess is told somebody has decided.
		on, chosen, refused bool
		says                string
	}{
		"a release used for the first time": {on: true, chosen: true, says: possessDisableName},
		"a build that is not a release":     {lay: func(t *testing.T, _ *host, _ *systemd) { asVersion(t, "") }},
		"an earlier choice":                 {chosen: true, lay: func(t *testing.T, _ *host, _ *systemd) { choose(t) }},
		"a unit from somebody else":         {chosen: true, says: serviceForeignNote, lay: func(t *testing.T, _ *host, s *systemd) { foreign(t, s) }},
		"a running unit from somebody else that has gone": {chosen: true, says: serviceForeignNote, lay: func(t *testing.T, _ *host, s *systemd) {
			s.set(func() { s.loaded, s.active, s.sub = "[Service]\nExecStart=/bin/true\n", "active", "running" })
		}},
		"a running unit that systemd has forgotten": {chosen: true, lay: func(t *testing.T, _ *host, s *systemd) {
			s.set(func() { s.active, s.sub = "active", "running" })
		}},
		"a link that leads nowhere": {chosen: true, says: serviceLinkedNote, lay: func(t *testing.T, _ *host, s *systemd) {
			if err := errors.Join(os.MkdirAll(filepath.Dir(s.unit), 0o755), os.Symlink("/unmounted/qrouton.service", s.unit)); err != nil {
				t.Fatal(err)
			}
		}},
		"a masked unit": {chosen: true, says: serviceMaskedNote, lay: func(_ *testing.T, _ *host, s *systemd) { s.set(func() { s.masked = true }) }},
		"a unit of ours that is off": {chosen: true, says: serviceOffNote, lay: func(t *testing.T, h *host, s *systemd) {
			enabledAndStopped(t, h, s)
			h.succeeds(t, possessDisableName)
			_ = os.Remove(serviceChoicePath())
		}},
		"no user manager":       {lay: func(t *testing.T, h *host, _ *systemd) { h.tool(t, "systemctl", "exit 1") }},
		"an overridden root":    {says: "QROUTON_ROOT", lay: func(t *testing.T, _ *host, _ *systemd) { t.Setenv("QROUTON_ROOT", t.TempDir()) }},
		"overridden owners":     {says: "QROUTON_ORGS", lay: func(t *testing.T, _ *host, _ *systemd) { t.Setenv("QROUTON_ORGS", "acme") }},
		"linger off":            {refused: true, lay: func(t *testing.T, h *host, _ *systemd) { h.tool(t, "loginctl", "echo no") }},
		"a login shell's PATH":  {refused: true, lay: func(t *testing.T, h *host, _ *systemd) { h.loginShell(t, "exit 1") }},
		"systemd refusing":      {says: "refused to enable", lay: func(_ *testing.T, _ *host, s *systemd) { s.set(func() { s.refuse = "enable" }) }},
		"systemd not reloading": {says: "refused to daemon-reload", lay: func(_ *testing.T, _ *host, s *systemd) { s.set(func() { s.refuse = "daemon-reload" }) }},
		"linger off where nothing checks it": {says: userscope.EnableLingerCmd, lay: func(t *testing.T, h *host, _ *systemd) {
			h.tool(t, "systemd-run", "exit 1")
			h.tool(t, "loginctl", "echo no")
		}},
		"a record that cannot be read": {chosen: true, lay: func(t *testing.T, _ *host, _ *systemd) {
			if err := os.Symlink(serviceChoiceName, serviceChoicePath()); err != nil {
				t.Fatal(err)
			}
		}},
	} {
		t.Run(name, func(t *testing.T) {
			h, s := newManagedHost(t)
			asVersion(t, "1.0.0")
			s.set(func() { s.version = "1.0.0" })
			if tc.lay != nil {
				tc.lay(t, h, s)
			}
			s.told()
			out, err := h.run()
			if tc.refused != (err != nil) || !strings.Contains(out, tc.says) {
				t.Fatalf("possess = %q, %v", out, err)
			}
			if tc.says == "" && strings.Contains(out, "systemd") {
				t.Fatalf("possess = %q, where it has nothing to say of systemd", out)
			}
			told := s.told()
			refusing := strings.HasPrefix(tc.says, "refused")
			if !tc.on && !refusing && slices.Contains(told, "enable") {
				t.Fatalf("systemd was told %q", told)
			}
			if d, _ := workbench.Look(); d.Managed != tc.on || (d.Socket == "") != tc.refused {
				t.Fatalf("possess left %+v", d)
			}
			if serviceChosen() != tc.chosen {
				t.Fatalf("a choice is recorded: %v, want %v", serviceChosen(), tc.chosen)
			}
			if !refusing {
				return
			}
			s.set(func() { s.refuse = "" })
			if out := h.succeeds(t); !strings.Contains(out, serviceEnabledText) || !serving(t).Managed {
				t.Fatalf("once systemd answers, possess = %q", out)
			}
		})
	}
}

// Catches a possess that undoes possess disable, or that turns the service back
// on after its unit was deleted.
func TestPossessNeverTurnsTheServiceBackOn(t *testing.T) {
	h, s := newManagedHost(t)
	asVersion(t, "1.0.0")
	s.set(func() { s.version = "1.0.0" })
	h.succeeds(t)
	h.succeeds(t, possessDisableName)
	h.succeeds(t, possessStopName)
	s.await(t, "inactive")
	for _, gone := range []bool{false, true} {
		if gone {
			h.succeeds(t, possessStopName)
			if err := os.Remove(s.unit); err != nil {
				t.Fatal(err)
			}
		}
		s.told()
		if out := h.succeeds(t); strings.Contains(out, serviceEnabledText) {
			t.Fatalf("possess = %q", out)
		}
		if d := serving(t); d.Managed || slices.Contains(s.told(), "enable") {
			t.Fatalf("with the unit gone %v, possess left %+v", gone, d)
		}
	}
}

// Catches a first possess that leaves an idle daemon outside the service it has
// just turned on, or that moves one from under an agent.
func TestPossessMovesAnIdleDaemonAsItTurnsTheServiceOn(t *testing.T) {
	for _, busy := range []bool{false, true} {
		h, s := newManagedHost(t)
		t.Setenv(versionEnvVar, "1.0.0")
		h.ports.env = os.Environ()
		asVersion(t, "1.0.0")
		s.set(func() { s.version = "1.0.0" })
		h.start(t)
		first := serving(t)
		if busy {
			h.startsAgent(t, first.Socket)
		}
		out := h.succeeds(t)
		if d := serving(t); d.Managed == busy || (d == first) != busy || strings.Contains(out, serviceLaterText) != busy || !strings.Contains(out, serviceEnabledText) {
			t.Fatalf("with an agent running %v, possess left %+v and said %q", busy, d, out)
		}
	}
}
