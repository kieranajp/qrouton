package main

import (
	"bytes"
	"context"
	"crypto/rand"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"io/fs"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/creack/pty"
	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/link"
	"github.com/kieranajp/qrouton/internal/workbench"
	"golang.org/x/sys/unix"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"
)

// connector is a far host with qrouton connect run against it from here.
type connector struct{ *far }

func newConnector(t *testing.T) connector {
	t.Helper()
	f := connector{newFar(t)}
	f.script(t, "bin/systemd-run", `while [ "$1" != -- ]; do shift; done; shift; exec "$@"`)
	t.Cleanup(func() {
		if t.Failed() {
			for _, log := range f.linkFiles(t) {
				if said, err := os.ReadFile(log); err == nil {
					t.Logf("%s:\n%s", log, said)
				}
			}
		}
		f.nothingLeft(t)
	})
	return f
}

// connecting is one qrouton connect.
type connecting struct {
	cmd      *exec.Cmd
	out, err lockedBuffer
	ended    chan struct{}
}

func (f connector) command(args ...string) *exec.Cmd {
	return exec.Command(f.ports.bin, append([]string{connectName}, args...)...)
}

func (f connector) connect(t *testing.T, args ...string) *connecting {
	t.Helper()
	return run(t, f.command(args...))
}

func run(t *testing.T, cmd *exec.Cmd) *connecting {
	t.Helper()
	c := &connecting{cmd: cmd, ended: make(chan struct{})}
	cmd.Stdout, cmd.Stderr = &c.out, &c.err
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	go func() { _ = cmd.Wait(); close(c.ended) }()
	t.Cleanup(func() { _ = cmd.Process.Kill(); <-c.ended })
	return c
}

// socket waits for the line a script would.
func (c *connecting) socket(t *testing.T) string {
	t.Helper()
	eventually(t, "the socket path", func() bool {
		select {
		case <-c.ended:
			t.Fatalf("connect exited with %d, saying %s", c.cmd.ProcessState.ExitCode(), c.err.String())
		default:
		}
		return strings.HasSuffix(c.out.String(), "\n")
	})
	return strings.TrimSuffix(c.out.String(), "\n")
}

func (c *connecting) exits(t *testing.T, want int) {
	t.Helper()
	select {
	case <-c.ended:
	case <-time.After(processWait):
		t.Fatalf("connect was still running after %v, saying %s", processWait, c.err.String())
	}
	if got := c.cmd.ProcessState.ExitCode(); got != want {
		t.Fatalf("connect exited with %d, want %d, saying %s", got, want, c.err.String())
	}
}

func (f connector) linkFiles(t *testing.T) []string {
	t.Helper()
	found, err := filepath.Glob(filepath.Join(filepath.Dir(f.descriptor()), "link-*"))
	if err != nil {
		t.Fatal(err)
	}
	return found
}

// links are the link processes that this test binary started.
func (f connector) links(t *testing.T) (pids []int) {
	t.Helper()
	out, err := exec.Command("ps", "-A", "-ww", "-o", "pid=,args=").Output()
	if err != nil {
		t.Fatal(err)
	}
	for line := range strings.Lines(string(out)) {
		var pid int
		var bin, internal, name string
		if n, _ := fmt.Sscan(line, &pid, &bin, &internal, &name); n == 4 && bin == f.ports.bin && internal == launch.InternalCommand && name == launch.LinkSubcommand {
			pids = append(pids, pid)
		}
	}
	return pids
}

func (f connector) nothingLeft(t *testing.T) {
	t.Helper()
	eventually(t, "the link and its files to go", func() bool { return len(f.linkFiles(t)) == 0 && len(f.links(t)) == 0 })
	f.allGone(t)
}

// Catches a script that starts before the socket works, or reads more than the
// path, and a Ctrl-C that looks like a failure or leaves something behind.
func TestConnectPrintsOnlyASocketThatWorks(t *testing.T) {
	needsSession(t)
	f := newConnector(t)
	f.start(t)
	c := f.connect(t, farHost)
	socket := c.socket(t)
	raw, err := api.DialUnix(socket)
	if err != nil {
		t.Fatal(err)
	}
	attached(t, raw)
	if !strings.Contains(c.err.String(), "Connected to "+farHost+", qrouton "+api.Build("")) {
		t.Fatalf("stderr = %q", c.err.String())
	}
	if err := c.cmd.Process.Signal(syscall.SIGINT); err != nil {
		t.Fatal(err)
	}
	c.exits(t, 0)
	if c.out.String() != socket+"\n" {
		t.Fatalf("stdout = %q", c.out.String())
	}
	f.nothingLeft(t)
	check := f.connect(t, "--check", farHost)
	check.exits(t, 0)
	if want := fmt.Sprintf("Connected to %s, qrouton %s\n", farHost, api.Build("")); check.out.String() != want {
		t.Fatalf("--check printed %q, want %q", check.out.String(), want)
	}
}

// otherProtocol is a daemon that speaks another protocol, published where the
// far relay looks. An older one sends no build.
func (f connector) otherProtocol(t *testing.T, build string) {
	t.Helper()
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	control, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	listener, err := net.Listen("unix", workbench.GRPCPath(socket))
	if err != nil {
		t.Fatal(err)
	}
	server := grpc.NewServer()
	qroutonv1.RegisterWorkbenchServiceServer(server, otherWorkbench{build: build})
	go func() { _ = server.Serve(listener) }()
	if err := workbench.Publish(socket); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		workbench.Unpublish(socket)
		server.Stop()
		_ = control.Close()
	})
}

type otherWorkbench struct {
	qroutonv1.UnimplementedWorkbenchServiceServer
	build string
}

func (o otherWorkbench) Hello(ctx context.Context, _ *qroutonv1.HelloRequest) (*qroutonv1.HelloResponse, error) {
	if o.build != "" {
		_ = grpc.SetTrailer(ctx, metadata.Pairs(api.BuildTrailer, o.build))
	}
	return nil, status.Error(codes.FailedPrecondition, "the client speaks protocol 2 and the core speaks 99")
}

// Catches a script that hangs, or cannot tell one failure from another, and
// words of ssh's that are lost.
func TestConnectWithNobodyToAskExitsWithTheReason(t *testing.T) {
	for _, tc := range []struct {
		name     string
		sessions bool
		spoil    func(*testing.T, connector)
		exit     int
		says     []string
	}{
		{"refused key", false, func(t *testing.T, f connector) { f.write(t, "authorized", "", 0o600) }, 3, []string{"Permission denied (publickey)", "no terminal"}},
		{"unknown host key", false, func(t *testing.T, f connector) { f.write(t, "known", "", 0o600) }, 3, []string{"Host key verification failed", "no terminal"}},
		{"no daemon", true, func(*testing.T, connector) {}, 4, []string{"qrouton isn't running on forge"}},
		{"no qrouton", true, func(t *testing.T, f connector) { f.write(t, "home/.profile", "PATH=/usr/bin:/bin\n", 0o600) }, 4, []string{"not found", "login shell cannot find qrouton"}},
		{"another protocol", true, func(t *testing.T, f connector) { f.otherProtocol(t, "0.99.0") }, 5, []string{"qrouton 0.99.0", api.Build(""), "the core speaks 99"}},
		{"another protocol from an older build", true, func(t *testing.T, f connector) { f.otherProtocol(t, "") }, 5, []string{"the core speaks 99"}},
		{"unreachable host", false, func(t *testing.T, f connector) { f.config(t, "ProxyCommand sh -c 'echo no route >&2; exit 1'") }, 6, []string{"no route"}},
		{"no ssh", false, func(t *testing.T, f connector) { t.Setenv("PATH", t.TempDir()) }, 1, []string{"executable file not found"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if tc.sessions {
				needsSession(t)
			}
			f := newConnector(t)
			tc.spoil(t, f)
			c := f.connect(t, farHost)
			c.exits(t, tc.exit)
			for _, want := range tc.says {
				if strings.Count(c.err.String(), want) != 1 {
					t.Errorf("stderr = %q, want %q in it once", c.err.String(), want)
				}
			}
			if c.out.String() != "" {
				t.Errorf("stdout = %q", c.out.String())
			}
			t.Setenv("PATH", "/usr/bin:/bin")
			f.nothingLeft(t)
		})
	}
	for _, args := range [][]string{{}, {"-oProxyCommand=true"}, {"--", "-oProxyCommand=true"}, {farHost, "--check"}} {
		if err := commandLine().Run(append([]string{appName, connectName}, args...)); err == nil {
			t.Errorf("connect %q was accepted", args)
		}
	}
}

// Catches ssh's words cut to a last few lines on their way through the link.
func TestConnectPassesOnAllThatSSHSays(t *testing.T) {
	f := newConnector(t)
	var long strings.Builder
	for n := range 1000 {
		fmt.Fprintf(&long, "line %d of what the proxy says, \u00e9\n", n)
	}
	f.write(t, "words", long.String(), 0o600)
	f.config(t, "ProxyCommand sh -c 'cat "+f.path("words")+" >&2; exit 1'")
	c := f.connect(t, farHost)
	c.exits(t, 6)
	if !strings.HasPrefix(c.err.String(), long.String()) || strings.Count(c.err.String(), "line 999 ") != 1 {
		t.Fatalf("ssh's words became %q", c.err.String())
	}
}

// Catches a second sign-in for a second holder, two links from a race to start
// one, and a link that outlives its holders or goes with the first of them.
func TestConnectHoldersShareOneLinkUntilTheLastDies(t *testing.T) {
	needsSession(t)
	f := newConnector(t)
	f.start(t)
	signIns := 0
	for _, order := range [][]int{{0, 1, 2}, {2, 1, 0}} {
		var holders []*connecting
		for range order {
			holders = append(holders, f.connect(t, farHost))
		}
		socket := holders[0].socket(t)
		for _, c := range holders[1:] {
			if got := c.socket(t); got != socket {
				t.Fatalf("holders were given %s and %s", socket, got)
			}
		}
		signIns++
		if links := f.links(t); len(links) != 1 || f.acceptedSignIns() != signIns {
			t.Fatalf("%d links and %d sign-ins, want 1 and %d", len(links), f.acceptedSignIns(), signIns)
		}
		for n, holder := range order {
			raw, err := api.DialUnix(socket)
			if err != nil {
				t.Fatal(err)
			}
			attached(t, raw)
			_ = raw.Close()
			if err := holders[holder].cmd.Process.Kill(); err != nil {
				t.Fatal(err)
			}
			<-holders[holder].ended
			if n < len(order)-1 {
				time.Sleep(100 * time.Millisecond)
			}
		}
		f.nothingLeft(t)
	}
}

// program drives connect --json as a window does.
type program struct {
	*connecting
	in     *json.Encoder
	close  func() error
	events chan link.Event
}

func (f connector) program(t *testing.T) *program {
	t.Helper()
	cmd := f.command("--json", farHost)
	in, err := cmd.StdinPipe()
	if err != nil {
		t.Fatal(err)
	}
	read, write := io.Pipe()
	p := &program{in: json.NewEncoder(in), close: in.Close, events: make(chan link.Event, 1000)}
	p.connecting = &connecting{cmd: cmd, ended: make(chan struct{})}
	cmd.Stdout, cmd.Stderr = write, &p.err
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	go func() { _ = cmd.Wait(); _ = write.Close(); close(p.ended) }()
	go func() {
		defer close(p.events)
		for decoder := json.NewDecoder(read); ; {
			var e link.Event
			if decoder.Decode(&e) != nil {
				return
			}
			p.events <- e
		}
	}()
	t.Cleanup(func() { _ = cmd.Process.Kill(); <-p.ended })
	return p
}

func (p *program) send(t *testing.T, r link.Request) {
	t.Helper()
	if err := p.in.Encode(r); err != nil {
		t.Fatal(err)
	}
}

// until gives the next event that is wanted, and all that ssh said before it.
func (p *program) until(t *testing.T, what string, wanted func(link.Event) bool) (link.Event, string) {
	t.Helper()
	var said bytes.Buffer
	for limit := time.After(processWait); ; {
		select {
		case e, ok := <-p.events:
			if !ok {
				t.Fatalf("no %s before connect ended, saying %s", what, p.err.String())
			}
			if e.Format != link.Format {
				t.Fatalf("a message carries format %d", e.Format)
			}
			said.Write(e.Output)
			if wanted(e) {
				return e, said.String()
			}
		case <-limit:
			t.Fatalf("no %s in %v", what, processWait)
		}
	}
}

func stateIs(want link.State) func(link.Event) bool {
	return func(e link.Event) bool { return e.State == want }
}

// Catches a frozen link that nobody hears of, one that comes back somewhere
// else, and input sent again when nobody knows whether it arrived.
func TestConnectRecoversAFrozenLinkWithoutRepeatingInput(t *testing.T) {
	needsSession(t)
	t.Setenv(keepaliveEnvVar, "1,2")
	f := newConnector(t)
	f.start(t)
	p := f.program(t)
	p.send(t, link.Request{Verb: link.Try})
	up, _ := p.until(t, "connection", stateIs(link.Up))
	raw, err := api.DialUnix(up.Socket)
	if err != nil {
		t.Fatal(err)
	}
	conn, stream := attached(t, raw)
	typed := f.runAgent(t, conn)
	terminals := qroutonv1.NewTerminalServiceClient(conn)
	typed.Data = []byte("before\n")
	if _, err := terminals.Write(t.Context(), typed); err != nil {
		t.Fatal(err)
	}
	heard(t, stream, "heard before 1")

	frozen := descendants(t, f.pids("sshs")[0])
	if len(frozen) < 3 {
		t.Fatalf("found %v below ssh, want an sshd, its session and the relay", frozen)
	}
	t.Cleanup(func() { signalAll(t, syscall.SIGKILL, frozen) })
	signalAll(t, syscall.SIGSTOP, frozen)
	began := time.Now()
	const lines = 20
	for n := range lines {
		ctx, cancel := context.WithTimeout(t.Context(), 100*time.Millisecond)
		typed.Data = fmt.Appendf(nil, "typed-%d\n", n)
		_, _ = terminals.Write(ctx, typed)
		cancel()
	}
	lost, said := p.until(t, "lost link", stateIs(link.Retrying))
	if took := time.Since(began); lost.Reason != link.Lost || lost.Own || !strings.Contains(lost.Text, "not responding") || !strings.Contains(said, "not responding") || took > 30*time.Second {
		t.Fatalf("a frozen link says %+v after %v, and ssh said %q", lost, took, said)
	}
	for ended := error(nil); ended == nil; {
		_, ended = stream.Recv()
	}
	if again, _ := p.until(t, "second connection", stateIs(link.Up)); again.Socket != up.Socket {
		t.Fatalf("the link came back at %s, not %s", again.Socket, up.Socket)
	}
	// What was on its way when the host froze may still arrive, but once.
	signalAll(t, syscall.SIGCONT, frozen)

	resumed, err := qroutonv1.NewEventServiceClient(conn).Subscribe(t.Context(), &qroutonv1.SubscribeRequest{Session: new(string)}, grpc.WaitForReady(true))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := resumed.Header(); err != nil {
		t.Fatal(err)
	}
	if _, err := terminals.Attach(t.Context(), &qroutonv1.AttachRequest{TerminalId: typed.TerminalId}); err != nil {
		t.Fatal(err)
	}
	typed.Data = []byte("after\n")
	if _, err := terminals.Write(t.Context(), typed); err != nil {
		t.Fatal(err)
	}
	seen := ""
	for !strings.Contains(seen, "heard after ") {
		resp, err := resumed.Recv()
		if err != nil {
			t.Fatal(err)
		}
		seen += string(resp.GetEvent().GetTerminalOutput().GetData())
	}
	if !strings.Contains(seen, "heard before 1") {
		t.Fatalf("the terminal's history is missing from %q", seen)
	}
	for n := range lines {
		if count := strings.Count(seen, fmt.Sprintf("heard typed-%d ", n)); count > 1 {
			t.Errorf("line %d arrived %d times", n, count)
		}
	}
	if err := p.close(); err != nil {
		t.Fatal(err)
	}
	p.exits(t, 0)
}

// Catches a daemon replaced by one that speaks another protocol, which every
// window would fail against, reported as still being retried.
func TestConnectStopsWhenItComesBackToAnotherProtocol(t *testing.T) {
	needsSession(t)
	f := newConnector(t)
	socket := f.start(t)
	c := f.connect(t, farHost)
	c.socket(t)
	f.signal(t, syscall.SIGTERM)
	eventually(t, "the daemon to stop", func() bool { return !workbench.Answered(socket) })
	f.otherProtocol(t, "0.99.0")
	if err := syscall.Kill(f.pids("sshs")[0], syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	c.exits(t, 5)
	if !strings.Contains(c.err.String(), "qrouton 0.99.0") {
		t.Fatalf("stderr = %q", c.err.String())
	}
}

// Catches a daemon's restart that costs the user another sign-in.
func TestConnectKeepsItsSignInWhileTheDaemonRestarts(t *testing.T) {
	needsSession(t)
	f := newConnector(t)
	socket := f.start(t)
	c := f.connect(t, farHost)
	path := c.socket(t)
	f.signal(t, syscall.SIGTERM)
	eventually(t, "the daemon to stop", func() bool { return !workbench.Answered(socket) })
	eventually(t, "the link to notice", func() bool {
		if client, err := net.Dial("unix", path); err == nil {
			_, _ = io.Copy(io.Discard, client)
			_ = client.Close()
		}
		return strings.Contains(c.err.String(), "qrouton isn't running on forge")
	})
	f.start(t)
	eventually(t, "the link to come back", func() bool { return strings.Count(c.err.String(), "Connected to forge") == 2 })
	if f.acceptedSignIns() != 1 || strings.Count(c.out.String(), "\n") != 1 {
		t.Fatalf("%d sign-ins, and stdout %q", f.acceptedSignIns(), c.out.String())
	}
}

// Catches a script handed the socket of a link whose daemon has stopped.
func TestConnectJoiningAStoppedDaemonPrintsNoSocket(t *testing.T) {
	needsSession(t)
	f := newConnector(t)
	socket := f.start(t)
	first := f.connect(t, farHost)
	first.socket(t)
	f.signal(t, syscall.SIGTERM)
	eventually(t, "the daemon to stop", func() bool { return !workbench.Answered(socket) })
	joiner := f.connect(t, farHost)
	joiner.exits(t, 4)
	if joiner.out.String() != "" || strings.Contains(joiner.err.String(), "Connected") || f.acceptedSignIns() != 1 {
		t.Fatalf("stdout %q, stderr %q, and %d sign-ins", joiner.out.String(), joiner.err.String(), f.acceptedSignIns())
	}
}

// typist is a user at a terminal running connect.
type typist struct {
	*connecting
	terminal *os.File
	screen   *lockedBuffer
}

func (f connector) typist(t *testing.T) *typist {
	t.Helper()
	return startTyping(t, f.command(farHost))
}

func startTyping(t *testing.T, cmd *exec.Cmd) *typist {
	t.Helper()
	terminal, err := pty.Start(cmd)
	if err != nil {
		t.Fatal(err)
	}
	u := &typist{connecting: &connecting{cmd: cmd, ended: make(chan struct{})}, terminal: terminal, screen: &lockedBuffer{}}
	go func() { _, _ = io.Copy(u.screen, terminal) }()
	go func() { _ = cmd.Wait(); close(u.ended) }()
	t.Cleanup(func() { _ = cmd.Process.Kill(); <-u.ended; _ = terminal.Close() })
	return u
}

func (u *typist) sees(t *testing.T, want string) {
	t.Helper()
	eventually(t, fmt.Sprintf("%q on the terminal", want), func() bool { return strings.Contains(u.screen.String(), want) })
}

func (u *typist) types(t *testing.T, text string) {
	t.Helper()
	if _, err := u.terminal.WriteString(text); err != nil {
		t.Fatal(err)
	}
}

func echoes(t *testing.T, terminal *os.File) bool {
	t.Helper()
	settings, err := unix.IoctlGetTermios(int(terminal.Fd()), readTermios)
	if err != nil {
		t.Fatal(err)
	}
	return settings.Lflag&unix.ECHO != 0
}

// Catches a passphrase shown, or written to a file or an argument, and a
// terminal left silent by Ctrl-C at the prompt.
func TestConnectAsksAtTheTerminalAndKeepsTheAnswer(t *testing.T) {
	needsSession(t)
	f := newConnector(t)
	f.start(t)
	// Random, because this binary holds any constant and qrouton keeps copies of it.
	passphrase := rand.Text()
	if err := errors.Join(os.Remove(f.path("user")), os.Remove(f.path("user.pub")), os.Remove(f.path("known"))); err != nil {
		t.Fatal(err)
	}
	f.keygen(t, "user", passphrase)
	f.copyFile(t, "user.pub", "authorized", "")
	const prompt = "Enter passphrase for key"

	u := f.typist(t)
	u.sees(t, "(yes/no")
	if !echoes(t, u.terminal) {
		t.Fatal("the answer to a yes/no question is hidden")
	}
	u.types(t, "yes\n")
	u.sees(t, prompt)
	eventually(t, "the terminal to stop echoing", func() bool { return !echoes(t, u.terminal) })
	u.types(t, "\x03")
	eventually(t, "the terminal to echo again", func() bool { return echoes(t, u.terminal) })
	f.nothingLeft(t)

	u = f.typist(t)
	u.sees(t, prompt)
	eventually(t, "the terminal to stop echoing", func() bool { return !echoes(t, u.terminal) })
	u.types(t, passphrase+"\n")
	u.sees(t, ".grpc")
	if !echoes(t, u.terminal) {
		t.Fatal("the terminal is still silent after the answer")
	}
	args, err := exec.Command("ps", "-A", "-ww", "-o", "args=").Output()
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(args), passphrase) || strings.Contains(u.screen.String(), passphrase) {
		t.Fatal("the passphrase was shown")
	}
	for _, root := range []string{f.dir, f.sockets, f.root, os.Getenv("HOME"), os.Getenv("XDG_CONFIG_HOME"), os.Getenv("XDG_CACHE_HOME")} {
		if err := filepath.WalkDir(root, func(path string, entry fs.DirEntry, err error) error {
			if err != nil || !entry.Type().IsRegular() {
				return err
			}
			body, err := os.ReadFile(path)
			if strings.Contains(string(body), passphrase) {
				t.Errorf("the passphrase is in %s", path)
			}
			return err
		}); err != nil {
			t.Fatal(err)
		}
	}
	u.types(t, "\x03")
	<-u.ended
}

// Catches a passphrase echoed after Ctrl-Z and fg, when the shell has put the
// terminal back to how it likes it.
func TestConnectHidesTheAnswerAgainAfterASuspend(t *testing.T) {
	needsSession(t)
	f := newConnector(t)
	if err := errors.Join(os.Remove(f.path("user")), os.Remove(f.path("user.pub"))); err != nil {
		t.Fatal(err)
	}
	f.keygen(t, "user", rand.Text())
	f.copyFile(t, "user.pub", "authorized", "")
	u := startTyping(t, exec.Command("sh", "-c", `set -m; "$0" connect "$1"; stty echo; echo suspended; fg`, f.ports.bin, farHost))
	const prompt = "Enter passphrase for key"
	u.sees(t, prompt)
	eventually(t, "the terminal to stop echoing", func() bool { return !echoes(t, u.terminal) })
	u.types(t, "\x1a")
	u.sees(t, "suspended")
	eventually(t, "the question again", func() bool { return strings.Count(u.screen.String(), prompt) == 2 })
	if echoes(t, u.terminal) {
		t.Fatal("the answer would be shown")
	}
	u.types(t, "\x03")
	<-u.ended
}

// Catches a connect in the background suspended by its own prompt, where no
// kill would reach it.
func TestConnectInTheBackgroundCanBeEnded(t *testing.T) {
	f := newConnector(t)
	if err := os.Remove(f.path("known")); err != nil {
		t.Fatal(err)
	}
	shell := exec.Command("sh", "-c", `set -m; "$0" connect "$1" & echo $! > "$2"; wait`, f.ports.bin, farHost, f.path("background"))
	terminal, err := pty.Start(shell)
	if err != nil {
		t.Fatal(err)
	}
	ended := make(chan struct{})
	go func() { _, _ = io.Copy(io.Discard, terminal) }()
	go func() { _ = shell.Wait(); close(ended) }()
	t.Cleanup(func() { _ = shell.Process.Kill(); <-ended; _ = terminal.Close() })
	eventually(t, "ssh to be able to ask", func() bool {
		asking, _ := filepath.Glob(filepath.Join(filepath.Dir(f.descriptor()), "*.ask"))
		return len(asking) == 1 && len(f.pids("sshs")) == 1
	})
	time.Sleep(200 * time.Millisecond)
	connect := f.pids("background")[0]
	t.Cleanup(func() { _ = syscall.Kill(connect, syscall.SIGKILL) })
	// A shell goes as soon as its job is suspended.
	select {
	case <-ended:
		t.Fatal("its own prompt suspended it")
	default:
	}
	if gone(connect) {
		t.Fatal("it ended by itself")
	}
	signalAll(t, syscall.SIGTERM, []int{connect})
	select {
	case <-ended:
	case <-time.After(processWait):
		t.Fatal("it is still there")
	}
}

// Catches a question passed to somebody else once the holder it was put to has
// gone, and one left standing for a window that has cancelled.
func TestConnectWithdrawsItsQuestions(t *testing.T) {
	f := newConnector(t)
	if err := os.Remove(f.path("known")); err != nil {
		t.Fatal(err)
	}
	asked, other := f.program(t), f.program(t)
	other.until(t, "greeting", stateIs(link.Stopped))
	question := func() link.Event {
		asked.send(t, link.Request{Verb: link.Try, Ask: true})
		e, _ := asked.until(t, "question", func(e link.Event) bool { return e.Kind == link.KindQuestion })
		return e
	}
	first := question()
	asked.send(t, link.Request{Verb: link.Cancel})
	if e, _ := asked.until(t, "withdrawal", func(e link.Event) bool { return e.Kind == link.KindWithdrawn }); e.ID != first.ID {
		t.Fatalf("question %d was withdrawn, not %d", e.ID, first.ID)
	}
	if e, _ := asked.until(t, "end of the attempt", func(e link.Event) bool { return e.Tried }); e.State != link.Stopped || e.Reason != "" {
		t.Fatalf("a cancelled attempt ends as %+v", e)
	}
	question()
	if err := asked.cmd.Process.Kill(); err != nil {
		t.Fatal(err)
	}
	other.until(t, "attempt", stateIs(link.Connecting))
	other.until(t, "end of the attempt", stateIs(link.Stopped))
	other.until(t, "second attempt", stateIs(link.Connecting))
	other.until(t, "end of the attempt", func(e link.Event) bool {
		if e.Kind == link.KindQuestion {
			t.Fatal("the question went to another holder")
		}
		return e.State == link.Stopped
	})
	f.allGone(t)
}
