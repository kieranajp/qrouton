package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	hostscmd "github.com/kieranajp/qrouton/cmd/hosts"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/remote"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/testenv"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/urfave/cli/v2"
)

// runMainEnvVar makes the test binary act as qrouton itself, so the supervisor
// argv the workbench builds runs the real agent subcommand.
const runMainEnvVar = "QROUTON_TEST_RUN_MAIN"

// socketRootEnvVar keeps that process in the test's own socket directory.
const socketRootEnvVar = "QROUTON_TEST_SOCKET_ROOT"

// versionEnvVar is the release that process says it is.
const versionEnvVar = "QROUTON_TEST_VERSION"

// moveWaitEnvVar shortens how long that process waits for the service.
const moveWaitEnvVar = "QROUTON_TEST_MOVE_WAIT"

// keepaliveEnvVar overrides SSH ServerAliveInterval,ServerAliveCountMax in test children.
const keepaliveEnvVar = "QROUTON_TEST_KEEPALIVE"

// wailsEnvVar has that process stand in for a Wails window instead of drawing one.
const wailsEnvVar = "QROUTON_TEST_WAILS"

func linkBinary(bin, build string) (string, error) {
	dir := filepath.Join(childrenDir(), filepath.Base(build))
	if err := os.MkdirAll(dir, childDirMode); err != nil {
		return "", err
	}
	pinned := filepath.Join(dir, appName)
	staged := fmt.Sprintf("%s.%d", pinned, os.Getpid())
	_ = os.Remove(staged)
	if err := os.Link(bin, staged); err != nil {
		return pinBinary(bin, build)
	}
	if err := os.Rename(staged, pinned); err != nil {
		_ = os.Remove(staged)
		return pinBinary(bin, build)
	}
	return pinned, nil
}

func TestMain(m *testing.M) {
	if os.Getenv(runMainEnvVar) == "1" {
		pinDaemonBinary = linkBinary
		version = os.Getenv(versionEnvVar)
		if record := os.Getenv(wailsEnvVar); record != "" && len(os.Args) == 3 && os.Args[1] == "--"+workbenchSpecFlag {
			if spec, err := launch.ParseWorkbenchSpec(os.Args[2]); err == nil && !spec.Daemon {
				os.Exit(standInForWails(record, spec))
			}
		}
		if wait, err := time.ParseDuration(os.Getenv(moveWaitEnvVar)); err == nil {
			moveWait = wait
		}
		if raw := os.Getenv(keepaliveEnvVar); raw != "" {
			if a, b, ok := strings.Cut(raw, ","); ok {
				interval, errA := strconv.Atoi(a)
				count, errB := strconv.Atoi(b)
				if errA == nil && errB == nil && interval > 0 && count > 0 {
					remote.SetKeepaliveForTest(interval, count)
				}
			}
		}
		if root := os.Getenv(socketRootEnvVar); root != "" {
			workbench.SetSocketRootForTest(root)
		}
		main()
		os.Exit(0)
	}
	os.Exit(testenv.Main(m))
}

// standInForWails records its spec and says it is ready, unless a file beside the
// record tells it to die.
func standInForWails(record string, spec launch.WorkbenchSpec) int {
	f, err := os.OpenFile(record, os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o600)
	if err != nil {
		return 1
	}
	defer f.Close()
	if _, err := fmt.Fprintln(f, spec.Marshal()); err != nil {
		return 1
	}
	if _, err := os.Stat(record + ".dies"); err == nil {
		return 1
	}
	if err := spec.WindowReady(); err != nil {
		return 1
	}
	return 0
}

// The one line the user gets back has to name something they recognise and a log
// they can open.
func TestOpenedLineNamesTheSessionAndItsLog(t *testing.T) {
	chosen := launch.WorkbenchSpec{SessionRoot: "/sessions/api-web", Socket: "/tmp/qrouton-sock/501/ab.sock"}
	line := fmt.Sprintf(openedFormat, subject(chosen.SessionRoot), "window.log", workbenchLog(chosen))
	if !strings.Contains(line, "api-web") || !strings.Contains(line, "/sessions/api-web/.qrouton/workbench.log") {
		t.Fatalf("line = %q, want the session name and its log", line)
	}

	empty := launch.WorkbenchSpec{Socket: "/tmp/qrouton-sock/501/ab.sock"}
	line = fmt.Sprintf(openedFormat, subject(empty.SessionRoot), "window.log", workbenchLog(empty))
	if !strings.Contains(line, noSessionSubject) || !strings.Contains(line, "/tmp/qrouton-sock/501/ab.log") {
		t.Fatalf("line = %q, want an empty workbench and a log beside its socket", line)
	}
}

// Catches a daemon that writes its log through a linked private folder before
// the launch that would refuse it.
func TestALinkedPrivateFolderKeepsTheLogBesideTheSocket(t *testing.T) {
	root := t.TempDir()
	if err := os.Symlink(t.TempDir(), filepath.Join(root, ".qrouton")); err != nil {
		t.Fatal(err)
	}
	spec := launch.WorkbenchSpec{SessionRoot: root, Socket: "/tmp/qrouton-sock/501/ab.sock"}
	if got := workbenchLog(spec); got != "/tmp/qrouton-sock/501/ab.log" {
		t.Fatalf("log = %q, want it beside the socket", got)
	}
}

// The agent learns its own address only through the command the workbench builds
// as it boots that session.
func TestTheAgentCommandCarriesEachSessionsOwnSocket(t *testing.T) {
	cfg := &config.Config{Launch: map[string][]string{"codex": {"/bin/echo"}}}
	ports := testPorts(cfg, "codex", launch.EditorCommand{Argv: []string{"vi"}})

	sockets := map[string]string{}
	for _, slug := range []string{"alpha", "beta"} {
		root := t.TempDir()
		socket := "/tmp/qrouton-sock/501/" + slug + ".sock"
		command, err := ports.Agent(core.AgentRequest{SessionRoot: root, Socket: socket})
		if err != nil {
			t.Fatal(err)
		}
		handle, err := workbench.ParseHandle(flagValue(t, command.Argv, "--workbench-json"))
		if err != nil {
			t.Fatal(err)
		}
		if handle.Socket != socket || handle.SessionRoot != root {
			t.Fatalf("%s's supervisor got %#v, want the socket %q rooted at %q", slug, handle, socket, root)
		}
		if command.RunnerID != "codex" {
			t.Fatalf("%s resolved provider = %q, want codex", slug, command.RunnerID)
		}
		sockets[slug] = handle.Socket
	}
	if sockets["alpha"] == sockets["beta"] {
		t.Fatalf("both sessions' agents were pointed at %q", sockets["alpha"])
	}
}

func TestTheAgentCommandReturnsTheProviderResolvedForALegacyManifest(t *testing.T) {
	cfg := &config.Config{Launch: map[string][]string{
		"claude": {"/bin/echo"}, "codex": {"/bin/echo"}, "opencode": {"/bin/echo"},
	}}
	ports := testPorts(cfg, "", launch.EditorCommand{})
	command, err := ports.Agent(core.AgentRequest{SessionRoot: t.TempDir(), Socket: "/tmp/s.sock"})
	if err != nil {
		t.Fatal(err)
	}
	if command.RunnerID != "claude" {
		t.Fatalf("legacy manifest resolved provider = %q, want the first installed provider", command.RunnerID)
	}
}

// A cold start opens the dashboard: a session on disk, even one opened recently,
// boots no agent until the user picks it, and no editor on PATH keeps it shut.
func TestAColdStartWithSessionsOnDiskOpensNoSession(t *testing.T) {
	root := t.TempDir()
	t.Setenv("QROUTON_ROOT", root)
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("PATH", t.TempDir())
	t.Setenv("VISUAL", "")
	t.Setenv("EDITOR", "")
	dir := filepath.Join(root, "octopus")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := session.WriteManifest(dir, session.Manifest{Slug: "octopus", Mode: session.ModeAssistant}); err != nil {
		t.Fatal(err)
	}
	if err := session.MarkOpened(dir, time.Now()); err != nil {
		t.Fatal(err)
	}
	previous := detachProcess
	previousDiscovery := discoverProcess
	defer func() { detachProcess, discoverProcess = previous, previousDiscovery }()
	discoverProcess = func() workbench.Discovery { return workbench.Discovery{} }
	var got launch.WorkbenchSpec
	detachProcess = func(spec launch.WorkbenchSpec, _ []string, _ openDetached) error {
		got = spec
		return nil
	}

	for _, args := range [][]string{{appName}, {appName, "--desktop", "wails"}} {
		got = launch.WorkbenchSpec{}
		if err := commandLine().Run(args); err != nil {
			t.Fatal(err)
		}
		if got.SessionRoot != "" || got.Resume || got.Socket == "" {
			t.Fatalf("%v cold workbench spec = %+v, want a socket and no session to resume", args, got)
		}
		if len(got.Editor.Argv) != 0 {
			t.Fatalf("spec editor = %#v, want none", got.Editor)
		}
	}
}

// Two workbenches would each believe they were the only one holding a session's
// supervisor, so bare qrouton refuses while one is up and says where a session is
// started instead.
func TestOpeningAWorkbenchRefusesWhileOneIsUp(t *testing.T) {
	root := t.TempDir()
	t.Setenv("QROUTON_ROOT", root)
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	previous := detachProcess
	previousDiscovery := discoverProcess
	defer func() { detachProcess, discoverProcess = previous, previousDiscovery }()
	socket := filepath.Join(t.TempDir(), "workbench.sock")
	discoverProcess = func() workbench.Discovery { return workbench.Discovery{Socket: socket} }
	detachProcess = func(launch.WorkbenchSpec, []string, openDetached) error {
		t.Fatal("a second workbench detached")
		return nil
	}
	dir := filepath.Join(root, "octopus")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := session.WriteManifest(dir, session.Manifest{Slug: "octopus", Mode: session.ModeAssistant}); err != nil {
		t.Fatal(err)
	}
	err := open(rootContext(t))
	if err == nil {
		t.Fatal("qrouton opened a session with a workbench already open")
	}
	if !strings.Contains(err.Error(), "+ New session") {
		t.Fatalf("refusal %q does not point at the button in the running window", err)
	}
}

// Catches an unknown command opening a window, or being answered as if it named
// a session.
func TestAnUnknownCommandPointsAtARealOne(t *testing.T) {
	previous := detachProcess
	defer func() { detachProcess = previous }()
	detachProcess = func(launch.WorkbenchSpec, []string, openDetached) error { t.Error("a window was opened"); return nil }
	for arg, want := range map[string]string{
		"stop": "qrouton possess stop", "status": "qrouton possess status", "lifesum/api": "qrouton --help", "agent": "qrouton --help", "mode": "qrouton --help",
	} {
		err := commandLine().Run([]string{appName, arg})
		if !errors.Is(err, errUnknownCommand) || !strings.Contains(err.Error(), arg) || !strings.Contains(err.Error(), want) {
			t.Errorf("qrouton %s = %v, want it to name %q", arg, err, want)
		}
	}
	if err := commandLine().Run([]string{appName, possessName, "bogus"}); !errors.Is(err, errUnknownCommand) {
		t.Errorf("qrouton possess bogus = %v", err)
	}
}

func helpFor(t *testing.T, args ...string) string {
	t.Helper()
	var out bytes.Buffer
	app := commandLine()
	app.Writer = &out
	if err := app.Run(append(append([]string{appName}, args...), "--help")); err != nil {
		t.Fatal(err)
	}
	return out.String()
}

// Catches --help showing qrouton's own plumbing to users, a window's flag on a
// build with no window, and a helper missing from the list that explains it.
func TestHelpListsOnlyWhatIsPublic(t *testing.T) {
	help := helpFor(t)
	_, commands, _ := strings.Cut(help, "COMMANDS:")
	commands, options, _ := strings.Cut(commands, "GLOBAL OPTIONS:")
	var names []string
	for line := range strings.Lines(commands) {
		if fields := strings.Fields(line); len(fields) > 0 {
			names = append(names, fields[0])
		}
	}
	if !slices.Equal(names, []string{possessName, connectName, "help,"}) {
		t.Errorf("--help lists the commands %q", names)
	}
	for _, hidden := range []string{"--attach", "--runner", "--" + gpuiEndpointFlag, "--" + linearIssueFlag, "--" + workbenchSpecFlag} {
		if strings.Contains(options, hidden) {
			t.Errorf("--help shows %s", hidden)
		}
	}
	for _, flag := range []string{ticketFlag, desktopFlag} {
		if strings.Contains(options, "--"+flag) != hasWindow {
			t.Errorf("a build with a window %v lists the options %q", hasWindow, options)
		}
	}
	internal := helpFor(t, launch.InternalCommand)
	for _, want := range []string{"may change without notice", launch.AgentSubcommand + " ", launch.MCPSubcommand + " ",
		launch.AgentEventSubcommand + " ", launch.AgentNoticeSubcommand + " ", launch.ShellSubcommand + " ", launch.LinkSubcommand + " ", hostscmd.Command.Name + " "} {
		if !strings.Contains(internal, want) {
			t.Errorf("internal --help lacks %q", want)
		}
	}
}

// Catches a build that says nothing of its version, or hides that its tree was
// modified or its commit unknown.
func TestVersionTextNamesTheReleaseAndTheCommit(t *testing.T) {
	const commit = "ad7647e10123456789abcdef0123456789abcdef"
	for _, tc := range []struct {
		version, revision string
		modified          bool
		want              string
	}{
		{"0.19.0", commit, false, "0.19.0 ad7647e1"},
		{"0.19.0", commit, true, "0.19.0 ad7647e1-modified"},
		{"", commit, false, "ad7647e1"},
		{"", commit, true, "ad7647e1-modified"},
		{"0.19.0", "", true, "0.19.0 " + noRevision},
		{"", "", true, noRevision},
	} {
		if got := versionText(tc.version, tc.revision, tc.modified); got != tc.want {
			t.Errorf("versionText(%q, %q, %v) = %q, want %q", tc.version, tc.revision, tc.modified, got, tc.want)
		}
	}
	if app := commandLine(); app.Version == "" || version != "" {
		t.Errorf("a dev build reports %q, and gives the update check %q", app.Version, version)
	}
}

func TestLinearIssueColdLaunchCarriesTheCanonicalTicketAndPrompt(t *testing.T) {
	t.Setenv("QROUTON_ROOT", t.TempDir())
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("LINEAR_PROMPT", "Fix the login regression")
	previous := detachProcess
	previousDiscovery := discoverProcess
	defer func() { detachProcess, discoverProcess = previous, previousDiscovery }()
	discoverProcess = func() workbench.Discovery { return workbench.Discovery{} }
	var got launch.WorkbenchSpec
	detachProcess = func(spec launch.WorkbenchSpec, _ []string, _ openDetached) error {
		got = spec
		return nil
	}

	if err := open(rootContext(t, "--linear-issue", "lif-2841")); err != nil {
		t.Fatal(err)
	}
	if got.Ticket != "https://linear.app/issue/LIF-2841" || got.TicketPrompt != "Fix the login regression" ||
		got.SessionRoot != "" || got.Socket == "" {
		t.Fatalf("cold workbench spec = %+v", got)
	}
}

func TestLinearIssueRejectsInvalidOrExtraInputBeforeLaunch(t *testing.T) {
	previous := detachProcess
	defer func() { detachProcess = previous }()
	called := false
	detachProcess = func(launch.WorkbenchSpec, []string, openDetached) error { called = true; return nil }
	for _, args := range [][]string{
		{"--linear-issue", ""},
		{"--linear-issue", "not-an-issue"},
		{"--linear-issue", "LIF-2841", "extra"},
	} {
		if err := open(rootContext(t, args...)); err == nil {
			t.Fatalf("qrouton %v succeeded", args)
		}
	}
	if called {
		t.Fatal("invalid Linear input reached detach")
	}
}

func TestLinearIssueUsesThePublishedProcessEndpoint(t *testing.T) {
	t.Setenv("LINEAR_PROMPT", "Fix the warm path")
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	listener, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		_ = listener.Close()
		_ = os.Remove(socket)
	})
	previousDiscovery := discoverProcess
	defer func() { discoverProcess = previousDiscovery }()
	discoverProcess = func() workbench.Discovery { return workbench.Discovery{Socket: socket} }
	requests := make(chan workbench.Request, 1)
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			line, err := bufio.NewReader(conn).ReadBytes('\n')
			if err == nil {
				var req workbench.Request
				if json.Unmarshal(line, &req) == nil {
					requests <- req
					body, _ := json.Marshal(workbench.Response{Outcome: "queued"})
					_, _ = conn.Write(append(body, '\n'))
				}
			}
			_ = conn.Close()
		}
	}()

	if err := open(rootContext(t, "--linear-issue", "lif-2841")); err != nil {
		t.Fatal(err)
	}
	req := <-requests
	if req.Op != workbench.OpOpenTicket || req.Ticket == nil ||
		req.Ticket.URL != "https://linear.app/issue/LIF-2841" || req.Ticket.Prompt != "Fix the warm path" {
		t.Fatalf("live request = %+v", req)
	}
}

// eavesdrop publishes a daemon that only records what it is sent.
func eavesdrop(t *testing.T) (received chan string) {
	t.Helper()
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	received = make(chan string, 16)
	for _, path := range []string{socket, workbench.GRPCPath(socket)} {
		listener, err := net.Listen("unix", path)
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { _ = listener.Close() })
		go func() {
			for {
				conn, err := listener.Accept()
				if err != nil {
					return
				}
				buf := make([]byte, 64)
				_ = conn.SetReadDeadline(time.Now().Add(time.Second))
				if n, _ := conn.Read(buf); n > 0 {
					received <- string(buf[:n])
				}
				_ = conn.Close()
			}
		}()
	}
	if err := workbench.Publish(socket); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { workbench.Unpublish(socket) })
	return received
}

func sentNothing(t *testing.T, received <-chan string) {
	t.Helper()
	select {
	case got := <-received:
		t.Fatalf("the launcher sent %d bytes", len(got))
	case <-time.After(200 * time.Millisecond):
	}
}

// Catches a launcher handing its environment to whoever holds a directory it
// should not trust.
func TestALaunchSendsNothingToAnUntrustedDirectory(t *testing.T) {
	root := filepath.Dir(fixtureSocket(t))
	previous, detached := workbench.SetSocketRootForTest(root), detachProcess
	t.Cleanup(func() { workbench.SetSocketRootForTest(previous); detachProcess = detached })
	detachProcess = func(launch.WorkbenchSpec, []string, openDetached) error { t.Error("a daemon was started"); return nil }
	received := eavesdrop(t)
	if err := os.Chmod(root, 0o770); err != nil {
		t.Fatal(err)
	}
	if err := open(rootContext(t)); !errors.Is(err, workbench.ErrSocketDirectoryUnsafe) {
		t.Errorf("a launch over an untrusted directory = %v", err)
	}
	sentNothing(t, received)
}

func TestLinearIssueRefusesALegacyRunningWorkbench(t *testing.T) {
	previousDiscovery := discoverProcess
	defer func() { discoverProcess = previousDiscovery }()
	discoverProcess = func() workbench.Discovery { return workbench.Discovery{Legacy: true} }
	if err := open(rootContext(t, "--linear-issue", "LIF-2841")); !errors.Is(err, errLegacyWorkbench) {
		t.Fatalf("legacy workbench refusal = %v, want %v", err, errLegacyWorkbench)
	}
}

// rootContext is the root action's arguments as the CLI would hand them over.
func rootContext(t *testing.T, args ...string) *cli.Context {
	t.Helper()
	set := flag.NewFlagSet(appName, flag.ContinueOnError)
	set.String(linearIssueFlag, "", "")
	set.String(ticketFlag, "", "")
	set.String(workbenchSpecFlag, "", "")
	if err := set.Parse(args); err != nil {
		t.Fatal(err)
	}
	return cli.NewContext(cli.NewApp(), set, nil)
}

func flagValue(t *testing.T, argv []string, flag string) string {
	t.Helper()
	for i, arg := range argv {
		if arg == flag && i+1 < len(argv) {
			return argv[i+1]
		}
	}
	t.Fatalf("argv %v carries no %s", argv, flag)
	return ""
}

// A session recorded against an agent that has since left the machine must say
// so. Substituting whatever is installed would run the work under a runner the
// session was never assembled for, silently.
func TestTheAgentCommandRefusesARunnerThatIsGone(t *testing.T) {
	cfg := &config.Config{Launch: map[string][]string{"codex": {"/bin/echo"}}}
	ports := testPorts(cfg, "codex", launch.EditorCommand{Argv: []string{"vi"}})

	_, err := ports.Agent(core.AgentRequest{
		SessionRoot: t.TempDir(), Socket: "/tmp/s.sock", RunnerID: "no-such-agent",
	})
	if !errors.Is(err, launch.ErrRunnerUnavailable) {
		t.Fatalf("booting a session against a missing agent = %v, want %v", err, launch.ErrRunnerUnavailable)
	}
	if err != nil && !strings.Contains(err.Error(), "no-such-agent") {
		t.Fatalf("refusal %q does not name the agent the session recorded", err)
	}
}

// testPorts is the workbench's launch adapter, as workbenchProcess builds it.
func testPorts(cfg *config.Config, runner string, editor launch.EditorCommand) workbenchPorts {
	return workbenchPorts{cfg: cfg, bin: "/bin/qrouton",
		spec: launch.WorkbenchSpec{Runner: runner, Editor: editor}}
}

func TestTicketFlagCarriesTheCanonicalReferenceAndNoPrompt(t *testing.T) {
	t.Setenv("QROUTON_ROOT", t.TempDir())
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	// LINEAR_PROMPT belongs to Linear Desktop's own request. A ticket offered
	// from a terminal carries none, and must not inherit a stale one.
	t.Setenv("LINEAR_PROMPT", "Fix the login regression")
	previous := detachProcess
	previousDiscovery := discoverProcess
	defer func() { detachProcess, discoverProcess = previous, previousDiscovery }()
	discoverProcess = func() workbench.Discovery { return workbench.Discovery{} }
	var got launch.WorkbenchSpec
	detachProcess = func(spec launch.WorkbenchSpec, _ []string, _ openDetached) error {
		got = spec
		return nil
	}

	for _, tc := range []struct{ raw, want string }{
		{"https://github.com/Acme/API/issues/42", "https://github.com/acme/api/issues/42"},
		{"https://app.asana.com/0/123/456", "https://app.asana.com/0/123/456"},
		{"lif-2841", "https://linear.app/issue/LIF-2841"},
	} {
		t.Run(tc.raw, func(t *testing.T) {
			got = launch.WorkbenchSpec{}
			if err := open(rootContext(t, "--ticket", tc.raw)); err != nil {
				t.Fatal(err)
			}
			if got.Ticket != tc.want || got.TicketPrompt != "" || got.Socket == "" {
				t.Fatalf("cold workbench spec = %+v, want ticket %q and no prompt", got, tc.want)
			}
		})
	}
}

// Catches one of two tickets being dropped in silence.
func TestTwoTicketsAreRefused(t *testing.T) {
	previous := detachProcess
	defer func() { detachProcess = previous }()
	detachProcess = func(launch.WorkbenchSpec, []string, openDetached) error { t.Error("a window was opened"); return nil }
	err := open(rootContext(t, "--linear-issue", "lif-2841", "--ticket", "https://github.com/acme/api/issues/42"))
	if !errors.Is(err, errTwoTickets) {
		t.Fatalf("two tickets = %v, want %v", err, errTwoTickets)
	}
}

func TestTicketRejectsAnUnownedReferenceBeforeLaunch(t *testing.T) {
	previous := detachProcess
	defer func() { detachProcess = previous }()
	called := false
	detachProcess = func(launch.WorkbenchSpec, []string, openDetached) error { called = true; return nil }
	for _, args := range [][]string{
		{"--ticket", ""},
		{"--ticket", "not-a-ticket"},
		{"--ticket", "https://github.com/acme/api/pull/42"},
		{"--ticket", "https://example.com/issues/42"},
	} {
		if err := open(rootContext(t, args...)); err == nil {
			t.Fatalf("qrouton %v succeeded", args)
		}
	}
	if called {
		t.Fatal("an unowned ticket reached detach")
	}
}

func TestBootFailsForAMissingProfile(t *testing.T) {
	cfg := &config.Config{
		Launch:   map[string][]string{"claude": {"/bin/echo"}},
		Profiles: map[string][]config.RunnerProfile{"claude": {{ID: "work", Label: "Work", Dir: "/tmp/claude-work"}}},
	}
	ports := testPorts(cfg, "", launch.EditorCommand{})
	_, err := ports.Agent(core.AgentRequest{
		SessionRoot: t.TempDir(), Socket: "/tmp/s.sock", RunnerID: "claude", ProfileID: "gone",
	})
	if !errors.Is(err, launch.ErrProfileUnavailable) {
		t.Fatalf("booting on a missing profile = %v, want %v", err, launch.ErrProfileUnavailable)
	}
	if !strings.Contains(err.Error(), "claude") || !strings.Contains(err.Error(), "gone") {
		t.Fatalf("refusal %q does not name the runner and profile", err)
	}

	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	command, err := ports.Agent(core.AgentRequest{
		SessionRoot: t.TempDir(), Socket: "/tmp/s.sock", RunnerID: "claude", ProfileID: "work",
	})
	if err != nil {
		t.Fatal(err)
	}
	if command.ProfileID != "work" || flagValue(t, command.Argv, "--profile") != "work" {
		t.Fatalf("supervisor %q reports profile %q, want work", command.Argv, command.ProfileID)
	}
}

func TestRunnersPortListsDefaultThenNamedProfiles(t *testing.T) {
	cfg := &config.Config{
		Launch: map[string][]string{"claude": {"/bin/echo"}, "codex": {"/bin/echo"}},
		Profiles: map[string][]config.RunnerProfile{"claude": {
			{ID: "work", Label: "Work", Dir: "/tmp/claude-work"},
			{ID: "lifesum", Label: "Lifesum", Dir: "/tmp/claude-lifesum"},
		}},
	}
	rows, err := testPorts(cfg, "", launch.EditorCommand{}).Runners()
	if err != nil {
		t.Fatal(err)
	}
	var got []string
	for _, row := range rows {
		if row.ID != "claude" && row.ID != "codex" {
			continue
		}
		if !row.Installed {
			t.Fatalf("row %+v lost its runner's installed state", row)
		}
		got = append(got, row.ID+"/"+row.Profile+"/"+row.ProfileLabel)
	}
	want := []string{"claude//", "claude/work/Work", "claude/lifesum/Lifesum", "codex//"}
	if strings.Join(got, ",") != strings.Join(want, ",") {
		t.Fatalf("runner rows = %q, want %q", got, want)
	}
}

// Catches Settings showing a user's own command as the default it replaces.
func TestRunnersPortKeepsTheDefaultCommandBesideAnOverride(t *testing.T) {
	cfg := &config.Config{Launch: map[string][]string{"claude": {"/bin/echo", "mine"}}}
	rows, err := testPorts(cfg, "", launch.EditorCommand{}).Runners()
	if err != nil {
		t.Fatal(err)
	}
	for _, row := range rows {
		want := launch.DefaultCommand(row.ID)
		if len(want) == 0 || want[0] != row.ID || !slices.Equal(row.DefaultCommand, want) {
			t.Errorf("%s default command = %q, want %q", row.ID, row.DefaultCommand, want)
		}
	}
}

func TestLaunchStorageAdviceKeepsPathAndCause(t *testing.T) {
	for _, tc := range []struct {
		cause  error
		advice string
	}{
		{syscall.EDQUOT, "higher quota"},
		{syscall.ENOSPC, "filesystem containing"},
		{syscall.EACCES, ""},
	} {
		path := filepath.Join(t.TempDir(), "window-123")
		err := fmt.Errorf("startup: %w", &os.PathError{Op: "write", Path: path, Err: tc.cause})
		got := launchError(err)
		if tc.advice == "" {
			if got != err {
				t.Errorf("unrelated error changed to %v", got)
			}
			continue
		}
		var original *os.PathError
		if !errors.Is(got, tc.cause) || !errors.As(got, &original) || original.Path != path ||
			!strings.Contains(got.Error(), filepath.Dir(path)) || strings.Contains(got.Error(), filepath.Base(path)) || !strings.Contains(got.Error(), tc.advice) {
			t.Errorf("%v became %v", err, got)
		}
	}
}

func TestLegacyBusyNoticeReachesTerminalAndWindowWithoutChangingOtherNotes(t *testing.T) {
	// Installed daemons send this exact text over the control socket.
	const wire = "the workbench is still on an older build because it has work running; finish or unload it, then open qrouton again"
	notes := []string{wire, wire + "!"}
	var terminal bytes.Buffer
	reportLaunchNotes(&terminal, notes)
	want := fmt.Sprintln(logPrefix, olderBuildNotice) + fmt.Sprintln(logPrefix, wire+"!")
	if !slices.Equal(notes, []string{olderBuildNotice, wire + "!"}) || terminal.String() != want {
		t.Fatalf("window %q, terminal %q", notes, terminal.String())
	}
}
