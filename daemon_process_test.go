package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
)

const processWait = 30 * time.Second

func eventually(t *testing.T, what string, condition func() bool) {
	t.Helper()
	for deadline := time.Now().Add(processWait); !condition(); time.Sleep(10 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatalf("timed out waiting for %s", what)
		}
	}
}

// install is a machine of its own: config, cache, sockets and a session whose
// runner records its environment. Its daemons are this test binary.
type install struct {
	ports         workbenchPorts
	sockets, root string
	records       string
	// wails is where a stand-in for the Wails window writes the spec it was given.
	wails string
}

func newInstall(t *testing.T) *install {
	t.Helper()
	sockets := filepath.Dir(fixtureSocket(t))
	previous := workbench.SetSocketRootForTest(sockets)
	in := &install{sockets: sockets, root: t.TempDir(), records: t.TempDir(), wails: filepath.Join(t.TempDir(), "wails")}
	for name, value := range map[string]string{
		"HOME": t.TempDir(), "XDG_CONFIG_HOME": t.TempDir(), "XDG_CACHE_HOME": t.TempDir(), "QROUTON_ROOT": "", "QROUTON_ORGS": "",
		"GITHUB_TOKEN": "", runMainEnvVar: "1", socketRootEnvVar: sockets,
		// A display that no window can reach.
		"WAYLAND_DISPLAY": "qrouton-test", "DISPLAY": "", wailsEnvVar: in.wails,
	} {
		t.Setenv(name, value)
	}
	in.save(t, &config.Config{Root: in.root, Welcomed: true, Launch: map[string][]string{"codex": {recordingRunner(t, in.records)}}})
	dir := filepath.Join(in.root, "octopus")
	if err := os.Mkdir(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := session.WriteManifest(dir, session.Manifest{Slug: "octopus", Mode: session.ModeAssistant, Runner: "codex"}); err != nil {
		t.Fatal(err)
	}
	bin, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	in.ports = workbenchPorts{bin: bin, env: os.Environ()}
	t.Cleanup(func() {
		if socket, ok := in.ports.Find(); ok {
			in.signal(t, syscall.SIGTERM)
			eventually(t, "the last daemon to stop", func() bool { return !workbench.Answered(socket) })
		}
		workbench.SetSocketRootForTest(previous)
	})
	return in
}

func (in *install) save(t *testing.T, cfg *config.Config) {
	t.Helper()
	if err := config.Save(cfg); err != nil {
		t.Fatal(err)
	}
}

func (in *install) start(t *testing.T) string {
	t.Helper()
	socket, err := in.ports.Revive(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	return socket
}

func (in *install) descriptor() string {
	return filepath.Join(in.sockets, strconv.Itoa(os.Getuid()), "active-workbench.json")
}

func (in *install) pid(t *testing.T) int {
	t.Helper()
	body, err := os.ReadFile(in.descriptor())
	var published struct{ PID int }
	if err := errors.Join(err, json.Unmarshal(body, &published)); err != nil || published.PID <= 1 {
		t.Fatalf("descriptor %q, %v", body, err)
	}
	return published.PID
}

func (in *install) signal(t *testing.T, sig syscall.Signal) int {
	t.Helper()
	pid := in.pid(t)
	if err := syscall.Kill(pid, sig); err != nil {
		t.Fatal(err)
	}
	return pid
}

// window attaches as a desktop does and shows the session with its agent running.
func (in *install) window(t *testing.T, socket string) grpc.ClientConnInterface {
	t.Helper()
	conn, _ := attachedAt(t, workbench.Discovery{GRPC: workbench.GRPCPath(socket)})
	return conn
}

func attachedAt(t *testing.T, d workbench.Discovery) (grpc.ClientConnInterface, grpc.ServerStreamingClient[qroutonv1.SubscribeResponse]) {
	t.Helper()
	raw, err := api.DialUnix(d.GRPC)
	if err != nil {
		t.Fatal(err)
	}
	return attached(t, raw)
}

// attached introduces a windowless client on raw and subscribes it to the dashboard.
func attached(t *testing.T, raw *grpc.ClientConn) (grpc.ClientConnInterface, grpc.ServerStreamingClient[qroutonv1.SubscribeResponse]) {
	t.Helper()
	t.Cleanup(func() { _ = raw.Close() })
	hello, err := qroutonv1.NewWorkbenchServiceClient(raw).Hello(t.Context(), &qroutonv1.HelloRequest{
		Protocol: api.ProtocolVersion, Capabilities: []string{string(core.CapabilityWindow)}})
	if err != nil {
		t.Fatal(err)
	}
	conn := api.Identified(raw, hello.GetClientId())
	stream, err := qroutonv1.NewEventServiceClient(conn).Subscribe(t.Context(), &qroutonv1.SubscribeRequest{Session: new(string)})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := stream.Header(); err != nil {
		t.Fatal(err)
	}
	return conn, stream
}

func (in *install) runAgent(t *testing.T, conn grpc.ClientConnInterface) *qroutonv1.WriteRequest {
	t.Helper()
	return in.runSession(t, conn, "octopus")
}

func (in *install) runSession(t *testing.T, conn grpc.ClientConnInterface, slug string) *qroutonv1.WriteRequest {
	t.Helper()
	if _, err := qroutonv1.NewSessionServiceClient(conn).Show(t.Context(), &qroutonv1.SessionServiceShowRequest{Slug: slug}); err != nil {
		t.Fatal(err)
	}
	snapshot, err := qroutonv1.NewEventServiceClient(conn).Snapshot(t.Context(), &qroutonv1.EventServiceSnapshotRequest{})
	if err != nil {
		t.Fatal(err)
	}
	terminals, id := qroutonv1.NewTerminalServiceClient(conn), snapshot.GetChrome().GetTerminal()
	attached, err := terminals.Attach(t.Context(), &qroutonv1.AttachRequest{TerminalId: id})
	if err != nil {
		t.Fatal(err)
	}
	acquired, err := terminals.AcquireControl(t.Context(), &qroutonv1.AcquireControlRequest{TerminalId: id, Lifetime: attached.GetLifetime(),
		Size: &qroutonv1.TerminalSize{Cols: 80, Rows: 24}})
	if err != nil {
		t.Fatal(err)
	}
	return &qroutonv1.WriteRequest{TerminalId: id, Lifetime: attached.GetLifetime(), Generation: acquired.GetGeneration()}
}

func (in *install) present(t *testing.T, socket, build string) workbench.LaunchAnswer {
	t.Helper()
	answer, err := workbench.Launch(t.Context(), socket, workbench.LaunchRequest{Build: build, Protocol: api.ProtocolVersion, Bin: in.ports.bin, Env: os.Environ(), Interactive: true})
	if err != nil {
		t.Fatal(err)
	}
	return answer
}

func gone(pid int) bool { return errors.Is(syscall.Kill(pid, 0), syscall.ESRCH) }

// Catches a window with no way back once its daemon dies, and one that starts a
// second daemon beside a live one.
func TestRevivingFindsTheRunningDaemonOrStartsOne(t *testing.T) {
	in := newInstall(t)
	first := in.start(t)
	if again := in.start(t); again != first {
		t.Fatalf("reviving beside a live daemon gave %s, want %s", again, first)
	}
	in.signal(t, syscall.SIGKILL)
	eventually(t, "the daemon to die", func() bool { _, ok := in.ports.Find(); return !ok })
	in.ports.spec.Runner = "codex"
	next := in.start(t)
	if answer := in.present(t, next, api.Build("")); answer.Runner != "codex" {
		t.Fatalf("the revived daemon launches %q by default, want the window's codex", answer.Runner)
	}
	if found, ok := in.ports.Find(); next == first || !ok || found != next {
		t.Fatalf("revived %s after %s, and found %s, %v", next, first, found, ok)
	}
}

// Catches a daemon that cannot boot reported without the log that says why,
// and a closing window left waiting for one.
func TestRevivingADaemonThatCannotBootSaysWhereToLook(t *testing.T) {
	in := newInstall(t)
	if err := os.WriteFile(config.Path(), []byte("{"), 0o644); err != nil {
		t.Fatal(err)
	}
	_, err := in.ports.Revive(t.Context())
	if !errors.Is(err, launch.ErrWorkbenchExited) || !strings.Contains(err.Error(), in.sockets) || !strings.Contains(err.Error(), ".log") {
		t.Fatalf("reviving over a broken config = %v", err)
	}
	ctx, cancel := context.WithCancel(t.Context())
	err = workbench.WithLaunchLock(func() error {
		time.AfterFunc(50*time.Millisecond, cancel)
		_, err := in.ports.Revive(ctx)
		return err
	})
	if !errors.Is(err, context.Canceled) {
		t.Fatalf("a cancelled revival = %v", err)
	}
}

// Catches an upgrade that leaves an idle daemon on the old build, or one that
// replaces a daemon with an agent running.
func TestANewBuildReplacesOnlyAnIdleDaemon(t *testing.T) {
	in := newInstall(t)
	old := in.start(t)
	if answer := in.present(t, old, api.Build("")); answer.Replaced || len(answer.Notes) != 0 {
		t.Fatalf("a launch of the same build got %+v", answer)
	}
	retired := in.pid(t)
	if answer := in.present(t, old, "newer"); !answer.Replaced {
		t.Fatalf("an idle daemon answered %+v", answer)
	}
	eventually(t, "the old daemon to go", func() bool { return !workbench.Answered(old) })
	next, ok := in.ports.Find()
	if !ok || next == old || in.pid(t) == retired {
		t.Fatalf("after the handover %s, %v is published", next, ok)
	}

	in.runAgent(t, in.window(t, next))
	launchedEnv(t, in.records, 0)
	answer := in.present(t, next, "newer")
	if answer.Replaced || !slices.Contains(answer.Notes, olderBuildNotice) {
		t.Fatalf("a busy daemon answered %+v", answer)
	}
	if found, ok := in.ports.Find(); !ok || found != next {
		t.Fatalf("the busy daemon gave way to %s, %v", found, ok)
	}
}

// agentPID waits for the supervisor of the one agent running.
func agentPID(t *testing.T) (agent int) {
	t.Helper()
	pinned := filepath.Join(config.CacheDir(), "bin")
	eventually(t, "the agent supervisor", func() bool {
		out, err := exec.Command("ps", "-A", "-o", "pid=,args=").Output()
		if err != nil {
			t.Fatal(err)
		}
		for line := range strings.Lines(string(out)) {
			fields := strings.Fields(line)
			if len(fields) > 3 && strings.HasPrefix(fields[1], pinned) && fields[2] == launch.InternalCommand && fields[3] == launch.AgentSubcommand {
				agent, _ = strconv.Atoi(fields[0])
			}
		}
		return agent > 1
	})
	return agent
}

// Catches a daemon whose agents run whatever binary an install has since put
// at its path, and a stop that leaves the agent running.
func TestAgentsRunTheDaemonsOwnBuildAndStopWithIt(t *testing.T) {
	in := newInstall(t)
	socket := in.start(t)
	in.runAgent(t, in.window(t, socket))
	launchedEnv(t, in.records, 0)
	agent := agentPID(t)
	daemon := in.signal(t, syscall.SIGTERM)
	eventually(t, "the daemon and its agent to stop", func() bool { return gone(daemon) && gone(agent) && !workbench.Answered(socket) })
	if _, err := os.Stat(in.descriptor()); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("daemon %d left its descriptor: %v", daemon, err)
	}
}

// Catches saved settings that need a fresh daemon being refused on an idle one,
// or applied over a running agent.
func TestSavedRootsReplaceOnlyAnIdleDaemon(t *testing.T) {
	in := newInstall(t)
	first := in.start(t)
	conn := in.window(t, first)
	in.runAgent(t, conn)
	launchedEnv(t, in.records, 0)
	moved := t.TempDir()
	in.save(t, &config.Config{Root: moved, Welcomed: true})
	settings, sessions := qroutonv1.NewSettingsServiceClient(conn), qroutonv1.NewSessionServiceClient(conn)
	if _, err := settings.Relaunch(t.Context(), &qroutonv1.SettingsServiceRelaunchRequest{}); !errors.Is(api.FromStatus(err), core.ErrHostBusy) {
		t.Fatalf("relaunching over a running agent = %v", err)
	}
	if answer := in.present(t, first, api.Build("")); answer.Replaced || !slices.Contains(answer.Notes, rootPendingNotice) {
		t.Fatalf("a launch over a running agent got %+v", answer)
	}
	if _, err := sessions.Unload(t.Context(), &qroutonv1.SessionServiceUnloadRequest{Slug: "octopus"}); err != nil {
		t.Fatal(err)
	}
	if _, err := settings.Relaunch(t.Context(), &qroutonv1.SettingsServiceRelaunchRequest{}); err != nil {
		t.Fatalf("relaunching an idle daemon = %v", err)
	}
	eventually(t, "the old daemon to go", func() bool { return !workbench.Answered(first) })
	if next, ok := in.ports.Find(); !ok || next == first {
		t.Fatalf("after the relaunch %s, %v is published", next, ok)
	}
}

// brokenBuild is a binary that exits as soon as it starts.
func brokenBuild(t *testing.T) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), "broken")
	if err := os.WriteFile(path, []byte("#!/bin/sh\nexit 1\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	return path
}

// presented serves a daemon in this process and answers a launch as the
// launcher would send it.
func presented(t *testing.T, spec launch.WorkbenchSpec) (*daemon, func(workbench.LaunchRequest) workbench.LaunchAnswer) {
	t.Helper()
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	t.Setenv("QROUTON_ROOT", "")
	t.Cleanup(environ.Reset)
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true}
	if err := config.Save(cfg); err != nil {
		t.Fatal(err)
	}
	cfg, err := config.Load()
	if err != nil {
		t.Fatal(err)
	}
	previous := workbench.SetSocketRootForTest(filepath.Dir(fixtureSocket(t)))
	t.Cleanup(func() { workbench.SetSocketRootForTest(previous) })
	if spec.Socket, err = workbench.NewSocketPath(); err != nil {
		t.Fatal(err)
	}
	d := newDaemon(workbenchPorts{cfg: cfg, bin: brokenBuild(t), spec: spec})
	opts := d.options(d.ports)
	opts.Vault = nil
	ready := make(chan struct{})
	ctx, cancel := context.WithCancel(t.Context())
	done := make(chan error, 1)
	go func() {
		done <- d.serve(ctx, opts, func(socket string, first func() error) error {
			defer close(ready)
			return workbench.Claim(socket, first)
		}, workbench.Restore)
	}()
	t.Cleanup(func() {
		cancel()
		if err := <-done; err != nil {
			t.Error(err)
		}
	})
	select {
	case <-ready:
	case err := <-done:
		done <- err
		t.Fatal(err)
	}
	return d, func(req workbench.LaunchRequest) workbench.LaunchAnswer {
		t.Helper()
		req.Build = d.build
		answer, err := workbench.Launch(t.Context(), spec.Socket, req)
		if err != nil {
			t.Fatal(err)
		}
		return answer
	}
}

// Catches agents started later still running on the first launcher's
// environment, one program's launch replacing a terminal's, or a ticket's
// prompt and the launching session's own wiring leaking into other agents.
func TestATerminalLaunchRefreshesTheEnvironmentOfLaterAgents(t *testing.T) {
	_, launched := presented(t, launch.WorkbenchSpec{})
	config := os.Getenv("XDG_CONFIG_HOME")
	expect := func(want string) {
		t.Helper()
		if got := environ.Getenv("QR_WHO"); got != want {
			t.Fatalf("agents would run as %q, want %q", got, want)
		}
	}
	launched(workbench.LaunchRequest{Env: []string{"QR_WHO=linear"}})
	expect("linear")
	launched(workbench.LaunchRequest{Interactive: true, Env: []string{"QR_WHO=terminal", "LINEAR_PROMPT=fix it",
		launch.EditorEnvVar + "=stale", "XDG_CONFIG_HOME=/elsewhere"}})
	expect("terminal")
	for _, name := range []string{"LINEAR_PROMPT", launch.EditorEnvVar} {
		if got := environ.Getenv(name); got != "" {
			t.Fatalf("%s=%q reached later agents", name, got)
		}
	}
	if got := environ.Getenv("XDG_CONFIG_HOME"); got != config {
		t.Fatalf("agents would read config from %q, want the daemon's %q", got, config)
	}
	launched(workbench.LaunchRequest{Env: []string{"QR_WHO=linear"}})
	expect("terminal")
	launched(workbench.LaunchRequest{Interactive: true, Env: []string{"QR_WHO=second terminal"}})
	expect("second terminal")
}

// Catches a daemon that turns away a launcher from before --runner went.
func TestAnOlderLaunchersRunnerIsIgnored(t *testing.T) {
	d, _ := presented(t, launch.WorkbenchSpec{})
	conn, err := net.Dial("unix", d.ports.spec.Socket)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if _, err := fmt.Fprintf(conn, `{"op":"launch","launch":{"build":%q,"runner":"claude","env":["QR_WHO=older"]}}`+"\n", d.build); err != nil {
		t.Fatal(err)
	}
	var res workbench.Response
	if err := json.NewDecoder(conn).Decode(&res); err != nil || res.Error != "" || res.Launch == nil {
		t.Fatalf("an older launcher got %+v, %v", res, err)
	}
	if environ.Getenv("QR_WHO") != "older" {
		t.Fatal("the daemon did not take up an older launcher's environment")
	}
}

// Catches a hand edit that waits for a restart, and a broken one that passes in
// silence.
func TestALaunchAppliesConfigEdits(t *testing.T) {
	d, launched := presented(t, launch.WorkbenchSpec{})
	file, err := config.ReadFile()
	if err != nil {
		t.Fatal(err)
	}
	file.Editor = []string{"vim"}
	if err := config.Save(file); err != nil {
		t.Fatal(err)
	}
	if answer := launched(workbench.LaunchRequest{}); len(answer.Notes) != 0 || !slices.Equal(d.ports.cfg.Snapshot().Editor, []string{"vim"}) {
		t.Fatalf("a hand edit got %+v and left editor %v", answer, d.ports.cfg.Snapshot().Editor)
	}
	if err := os.WriteFile(config.Path(), []byte("{"), 0o644); err != nil {
		t.Fatal(err)
	}
	if answer := launched(workbench.LaunchRequest{}); len(answer.Notes) != 1 || !strings.Contains(answer.Notes[0], config.Path()) {
		t.Fatalf("a broken config.json got %+v", answer)
	}
}

// Catches a settings change and a launch each holding what the other waits
// for, which would wedge the daemon past even SIGTERM.
func TestASettingsChangeDuringALaunchCannotWedgeTheDaemon(t *testing.T) {
	d, _ := presented(t, launch.WorkbenchSpec{})
	answered := make(chan struct{})
	settled := make(chan error, 1)
	go func() {
		settled <- d.ports.cfg.Transact(func(*config.Config) error {
			go func() {
				defer close(answered)
				d.launched(workbench.LaunchRequest{Build: d.build, Env: os.Environ()})
			}()
			for d.mu.TryLock() {
				d.mu.Unlock()
				time.Sleep(time.Millisecond)
			}
			return d.replaceHost(func() (string, string) { return "", "" })
		})
	}()
	select {
	case err := <-settled:
		if !errors.Is(err, launch.ErrWorkbenchExited) {
			t.Fatalf("the settings change = %v", err)
		}
		<-answered
	case <-time.After(processWait):
		t.Fatal("the settings change and the launch wait on each other")
	}
}

// Catches a launch by Linear that the daemon answers with news nobody sees,
// or that repeats it on every ticket.
func TestATicketLaunchTellsTheOpenWindowOnce(t *testing.T) {
	d, launched := presented(t, launch.WorkbenchSpec{})
	raw, err := api.DialUnix(workbench.GRPCPath(d.ports.spec.Socket))
	if err != nil {
		t.Fatal(err)
	}
	defer raw.Close()
	hello, err := qroutonv1.NewWorkbenchServiceClient(raw).Hello(t.Context(), &qroutonv1.HelloRequest{
		Protocol: api.ProtocolVersion, Capabilities: []string{string(core.CapabilityWindow)}})
	if err != nil {
		t.Fatal(err)
	}
	stream, err := qroutonv1.NewEventServiceClient(api.Identified(raw, hello.GetClientId())).Subscribe(t.Context(), &qroutonv1.SubscribeRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := stream.Header(); err != nil {
		t.Fatal(err)
	}
	good, err := os.ReadFile(config.Path())
	if err != nil {
		t.Fatal(err)
	}
	for _, body := range []string{"{", "{", string(good), "{"} {
		if err := os.WriteFile(config.Path(), []byte(body), 0o644); err != nil {
			t.Fatal(err)
		}
		if answer := launched(workbench.LaunchRequest{Ticket: true, Env: os.Environ()}); answer.Windows != 1 || (body == "{") != (len(answer.Notes) != 0) {
			t.Fatalf("the launch over %q got %+v", body, answer)
		}
	}
	d.remote.Notice("last")
	notices := 0
	for {
		message, err := stream.Recv()
		if err != nil {
			t.Fatal(err)
		}
		call := message.GetEvent().GetCapabilityRequest()
		if strings.Contains(call.GetNotice().GetText(), config.Path()) {
			notices++
		}
		if call.GetNotice().GetText() == "last" {
			break
		}
	}
	if notices != 2 {
		t.Fatalf("the window was told %d times, want once for each time config.json broke", notices)
	}
}

// Catches a launcher that attaches to the daemon it has just replaced, opens a
// spare window over one on its way across.
func TestTheLauncherFollowsTheDaemonsAnswer(t *testing.T) {
	in := newInstall(t)
	in.ports.spec.Runner = "codex"
	old := in.start(t)
	previous, build := detachProcess, version
	t.Cleanup(func() { detachProcess, version = previous, build })
	var opened []launch.WorkbenchSpec
	detachProcess = func(spec launch.WorkbenchSpec, _ []string, _ openDetached) error {
		opened = append(opened, spec)
		return nil
	}
	version = "newer"
	if err := open(rootContext(t)); err != nil {
		t.Fatal(err)
	}
	next, ok := in.ports.Find()
	if !ok || next == old || len(opened) != 1 || opened[0].Daemon || opened[0].Socket != next || opened[0].Runner != "codex" {
		t.Fatalf("the launcher opened %+v with %s published in place of %s", opened, next, old)
	}
	in.window(t, next)
	eventually(t, "the window to be counted", func() bool {
		windows, err := daemonWindows(workbench.GRPCPath(next))
		return err == nil && windows == 1
	})
	if err := open(rootContext(t, "--"+ticketFlag, "https://linear.app/acme/issue/LIF-2841")); err != nil {
		t.Fatal(err)
	}
	last, ok := in.ports.Find()
	if !ok || last == next || len(opened) != 1 {
		t.Fatalf("a ticket over an open window opened %+v with %s published", opened, last)
	}
	in.window(t, last)
	answer, err := workbench.Launch(t.Context(), last, workbench.LaunchRequest{Build: "newest", Protocol: api.ProtocolVersion + 1, Bin: in.ports.bin, Env: os.Environ()})
	if err != nil || !answer.Replaced || answer.Windows != 0 {
		t.Fatalf("a build no open window can speak to got %+v, %v", answer, err)
	}
}

// Catches a successor that never starts taking the running daemon down too.
func TestAFailedSuccessorLeavesTheDaemonServing(t *testing.T) {
	d, _ := presented(t, launch.WorkbenchSpec{})
	answer, then := d.launched(workbench.LaunchRequest{Build: "newer", Bin: brokenBuild(t), Env: os.Environ()})
	if answer.Replaced || then != nil || len(answer.Notes) != 2 {
		t.Fatalf("a launch whose build cannot start got %+v", answer)
	}
	if _, err := daemonWindows(workbench.GRPCPath(d.ports.spec.Socket)); err != nil {
		t.Fatalf("the running daemon stopped: %v", err)
	}
}

// Catches a daemon that never notices its descriptor has been cleaned away.
func TestTheDaemonKeepsItsDescriptorPublished(t *testing.T) {
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true}
	d := newDaemon(workbenchPorts{cfg: cfg, spec: launch.WorkbenchSpec{Socket: fixtureSocket(t)}})
	d.restoreEvery = time.Millisecond
	ctx, cancel := context.WithCancel(t.Context())
	restored := make(chan string, 1)
	err := d.serve(ctx, core.Options{Root: cfg.Root, Config: cfg, Launcher: d.ports}, func(string, func() error) error { return nil }, func(socket string) error {
		select {
		case restored <- socket:
		default:
		}
		cancel()
		return nil
	})
	if err != nil || <-restored != d.ports.spec.Socket {
		t.Fatalf("the daemon stopped with %v", err)
	}
}

// Catches a pinned copy cut short or left unrunnable, and copies of old builds
// piling up in the cache.
func TestThePinnedBinaryIsWholeAndTheOnlyOneKept(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	source := filepath.Join(t.TempDir(), "qrouton")
	if err := os.WriteFile(source, []byte("#!/bin/sh\necho one\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	old, err := pinBinary(source, "old")
	if err != nil {
		t.Fatal(err)
	}
	pinned, err := pinBinary(source, "new")
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(source, []byte("#!/bin/sh\necho two\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	pruneBinaries("new")
	if out, err := exec.Command(pinned).Output(); err != nil || string(out) != "one\n" {
		t.Fatalf("the pinned build ran as %q, %v", out, err)
	}
	if _, err := os.Stat(old); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("the old build's copy is still there: %v", err)
	}
}

// Catches a release build that is never told its version, and so never offers a newer one.
func TestDaemonLooksForReleasesAsItsOwnVersion(t *testing.T) {
	was := version
	t.Cleanup(func() { version = was })
	version = "1.7.0"
	d := newDaemon(workbenchPorts{cfg: &config.Config{Root: t.TempDir()}})
	if got := d.options(d.ports).Version; got != version {
		t.Fatalf("core version = %q, want %q", got, version)
	}
}
