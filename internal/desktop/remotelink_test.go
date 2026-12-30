package desktop

import (
	"context"
	"errors"
	"fmt"
	"log"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/remote"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

// fakeSSH stands in for ssh, whose body a test may change between runs.
type fakeSSH struct{ dir, relay string }

func newFakeSSH(t *testing.T) *fakeSSH {
	t.Helper()
	bin, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	root := workbench.SetSocketRootForTest("")
	workbench.SetSocketRootForTest(root)
	s := &fakeSSH{dir: t.TempDir(), relay: fmt.Sprintf("exec env %s=%q %q", relayEnvVar, root, bin)}
	script := fmt.Sprintf("#!/bin/sh\necho $$ >> %q\n. %q\n", filepath.Join(s.dir, "runs"), filepath.Join(s.dir, "body"))
	if err := os.WriteFile(filepath.Join(s.dir, "ssh"), []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", s.dir+string(os.PathListSeparator)+os.Getenv("PATH"))
	s.does(t, s.relay)
	return s
}

func (s *fakeSSH) does(t *testing.T, body string) {
	t.Helper()
	next := filepath.Join(s.dir, "next")
	if err := errors.Join(os.WriteFile(next, []byte(body+"\n"), 0o600), os.Rename(next, filepath.Join(s.dir, "body"))); err != nil {
		t.Fatal(err)
	}
}

func (s *fakeSSH) runs() []string {
	body, _ := os.ReadFile(filepath.Join(s.dir, "runs"))
	return strings.Fields(string(body))
}

// drop kills the newest ssh, as a dead link ends one.
func (s *fakeSSH) drop(t *testing.T) {
	t.Helper()
	runs := s.runs()
	pid, _ := strconv.Atoi(runs[len(runs)-1])
	if err := syscall.Kill(pid, syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
}

func publish(t *testing.T, a *adapterWorkbench) {
	t.Helper()
	if err := workbench.Publish(a.opts.Socket); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { workbench.Unpublish(a.opts.Socket) })
}

// remoteWindow attaches a window to whatever ssh reaches.
func remoteWindow(t *testing.T, a *adapterWorkbench) (*remoteLink, *workbenchClient, *fakeRenderer) {
	t.Helper()
	r := newFakeRenderer()
	link := newRemoteLink("forge", hooksInto(r, "forge"), func() {})
	link.machine = &Machine{host: "forge", link: link, emit: r.Emit, quit: func() {}}
	in, err := dialHost(link, "", r.Emit, newLocalClient(r, a.boot, nil))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(in.Close)
	waitFor(t, "the window to attach", func() bool { return link.message() == "" && in.chrome.target() != nil })
	return link, in, r
}

func (f *fakeRenderer) reloads() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.reloaded)
}

// Catches a dropped link that never comes back, or comes back to an empty
// terminal or a page that lost its state.
func fastHostBackoff(t *testing.T) {
	t.Helper()
	prevPause, prevConnect := hostPause, hostConnect
	hostPause = 50 * time.Millisecond
	hostConnect.Backoff.BaseDelay = 50 * time.Millisecond
	hostConnect.Backoff.MaxDelay = 100 * time.Millisecond
	t.Cleanup(func() { hostPause, hostConnect = prevPause, prevConnect })
}

func TestARemoteWindowAttachesAgainAfterADrop(t *testing.T) {
	fastHostBackoff(t)
	a, _ := hosted(t)
	publish(t, a)
	ssh := newFakeSSH(t)
	if err := a.kernel.OpenSession(a.opts.SessionRoot, false); err != nil {
		t.Fatal(err)
	}
	link, in, r := remoteWindow(t, a)
	id := a.kernel.Windows.Terminals("octopus")[0].ID
	if err := in.terminals.start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	if err := (&Term{terminals: in.terminals}).Write(id, encoded("before the drop\n")); err != nil {
		t.Fatal(err)
	}
	view := &adapterWorkbench{r: r}
	painted(t, view, ptyDataEvent+id, "before the drop", false)

	ssh.does(t, "sleep 0.3\n"+ssh.relay)
	ssh.drop(t)
	waitFor(t, "the window to say the link is lost", func() bool { return strings.Contains(link.message(), "Lost the connection to forge") })
	painted(t, view, ptyDataEvent+id, "before the drop", true)
	waitFor(t, "the window to clear the message", func() bool { return link.message() == "" })
	if r.reloads() != 0 || len(ssh.runs()) != 2 {
		t.Fatalf("the page reloaded %d times and ssh ran %d", r.reloads(), len(ssh.runs()))
	}
}

// Catches a page left showing sessions of a daemon the host has replaced.
func TestARemoteWindowReloadsOnceForTheHostsNextDaemon(t *testing.T) {
	fastHostBackoff(t)
	first, dying := hosted(t)
	second, _ := hosted(t)
	publish(t, first)
	newFakeSSH(t)
	link, _, r := remoteWindow(t, first)
	workbench.Unpublish(first.opts.Socket)
	publish(t, second)
	dying.Close()
	waitFor(t, "the page to reload", func() bool { return r.reloads() > 0 })
	time.Sleep(10 * resubscribeDelay)
	if r.reloads() != 1 || link.message() != "" {
		t.Fatalf("reloaded %d times, saying %q", r.reloads(), link.message())
	}
}

// Catches a window that keeps signing in to a host that refuses it, which gets
// its address blocked, and a Retry that then does nothing.
func TestARemoteWindowRepeatsARefusedSignInOnlyOnRetry(t *testing.T) {
	fastHostBackoff(t)
	a, _ := hosted(t)
	publish(t, a)
	ssh := newFakeSSH(t)
	link, _, _ := remoteWindow(t, a)
	ssh.does(t, "echo 'you@forge: Permission denied (publickey).' >&2; exit 255")
	ssh.drop(t)
	refused := func() bool { return strings.Contains(link.message(), "Permission denied") }
	waitFor(t, "the refusal", refused)
	time.Sleep(400 * time.Millisecond)
	if n := len(ssh.runs()); n != 2 {
		t.Fatalf("ssh ran %d times, want the first connection and one refusal", n)
	}
	redials, redial := 0, link.redial
	link.redial = func() { redials++; redial() }
	link.Retry()
	waitFor(t, "the retry", func() bool { return len(ssh.runs()) == 3 && refused() })
	if redials != 1 {
		t.Fatal("Retry left the attempt to gRPC's backoff")
	}
	time.Sleep(250 * time.Millisecond)
	if n := len(ssh.runs()); n != 3 {
		t.Fatalf("one Retry ran ssh %d times", n-2)
	}
	ssh.does(t, ssh.relay)
	link.Retry()
	waitFor(t, "the window to attach", func() bool { return link.message() == "" })
}

// Catches a lost window that cannot say why the host is out of reach.
func TestARemoteWindowSaysWhyItIsLost(t *testing.T) {
	fastHostBackoff(t)
	a, _ := hosted(t)
	publish(t, a)
	ssh := newFakeSSH(t)
	link, _, _ := remoteWindow(t, a)
	for body, want := range map[string]string{
		"exit 3":   "too old to connect to",
		"exit 4":   "qrouton isn't running on forge",
		"exit 127": "cannot find qrouton",
		"echo 'connect: No route to host' >&2; exit 255": "No route to host",
	} {
		ssh.does(t, body)
		ssh.drop(t)
		waitFor(t, "the window to say "+want, func() bool { return strings.Contains(link.message(), want) })
		ssh.does(t, ssh.relay)
		link.Retry()
		waitFor(t, "the window to attach again", func() bool { return link.message() == "" })
	}
	link.Retry()
	if link.message() != "" {
		t.Fatal("Retry covered a window whose link was back")
	}
	link.recover(t.Context(), status.Error(codes.FailedPrecondition, "the client speaks protocol 2 and the core speaks 3"))
	if got := link.message(); !strings.Contains(got, "speaks protocol 2 and the core speaks 3. Upgrade the one with the lower number") {
		t.Fatalf("over another protocol the window says %q", got)
	}
}

// localDaemons fails a test whose window looks for a daemon on this machine.
type localDaemons struct{ t *testing.T }

func (l localDaemons) Find() (string, bool) {
	l.t.Error("the window looked for a local daemon")
	return "", false
}

func (l localDaemons) Revive(context.Context) (string, error) {
	l.t.Error("the window started a local daemon")
	return "", errors.New("unwanted")
}

// Catches a window that does not say which machine it shows, one that opens on
// a host it cannot reach, and one that turns to this machine instead.
func TestARemoteWindowNamesItsHostOrNeverOpens(t *testing.T) {
	fastHostBackoff(t)
	a, _ := hosted(t)
	publish(t, a)
	ssh := newFakeSSH(t)
	if err := a.kernel.OpenSession(a.opts.SessionRoot, false); err != nil {
		t.Fatal(err)
	}
	r := newFakeRenderer()
	opts := Options{Host: "forge", Socket: "/nowhere/window.sock", Launcher: a.boot, Config: &config.Config{}, Reviver: localDaemons{t}}
	opts.remote = newRemoteLink(opts.Host, hooksInto(r, opts.Host), func() {})
	done := make(chan error, 1)
	go func() { done <- run(r, opts, r.Quit) }()
	if spec := <-r.opened; spec.Title != "qrouton — forge: octopus" {
		t.Fatalf("title = %q", spec.Title)
	}
	client := newLocalClient(r, a.boot, nil)
	client.showHost("forge")
	client.SessionShown("")
	if title := r.titles[mainWindowName]; title != "qrouton — forge" {
		t.Fatalf("title on the dashboard = %q", title)
	}
	r.Quit()
	if err := <-done; err != nil {
		t.Fatal(err)
	}

	ssh.does(t, "echo 'Could not resolve hostname forge' >&2; exit 255")
	if err := run(r, opts, r.Quit); err == nil || err.Error() != "Could not resolve hostname forge" {
		t.Fatalf("a host out of reach = %v", err)
	}
	if len(r.opened) != 0 {
		t.Fatal("a window opened on a host out of reach")
	}
}

// Catches a window that asks for a passphrase nobody clicked for, one whose
// Retry cannot ask, a cancel that ssh outlives, and an answer in the log.
func TestARemoteWindowAsksOnlyAfterRetry(t *testing.T) {
	fastHostBackoff(t)
	a, _ := hosted(t)
	publish(t, a)
	ssh := newFakeSSH(t)
	logged := &lockedLog{}
	log.SetOutput(logged)
	t.Cleanup(func() { log.SetOutput(os.Stderr) })
	link, _, r := remoteWindow(t, a)
	machine := link.machine
	asks := func(question string) func() bool { return func() bool { return machine.View().Question == question } }

	const secret = "throwaway-open-sesame"
	ssh.does(t, `if [ -z "$SSH_ASKPASS" ]; then echo 'Permission denied (publickey).' >&2; exit 255; fi
answer=$("$SSH_ASKPASS" "Passphrase: ") || { answer=$("$SSH_ASKPASS" "Again: "); exit 255; }
[ "$answer" = "`+secret+`" ] || exit 255
`+ssh.relay)
	ssh.drop(t)
	waitFor(t, "the refusal", func() bool { return strings.Contains(link.message(), "Permission denied") })
	if question := machine.View().Question; question != "" {
		t.Fatalf("an automatic retry asked %q", question)
	}

	machine.Retry()
	waitFor(t, "the question", asks("Passphrase: "))
	machine.Cancel()
	waitFor(t, "the refusal to come back", func() bool { return asks("")() && strings.Contains(link.message(), "Permission denied") })
	waitFor(t, "ssh to end", func() bool {
		runs := ssh.runs()
		pid, _ := strconv.Atoi(runs[len(runs)-1])
		return errors.Is(syscall.Kill(pid, 0), syscall.ESRCH)
	})

	machine.Retry()
	waitFor(t, "the question again", asks("Passphrase: "))
	machine.Answer(secret)
	waitFor(t, "the window to attach", func() bool { return link.message() == "" })
	r.mu.Lock()
	defer r.mu.Unlock()
	if strings.Contains(logged.String()+fmt.Sprint(r.events, r.alerts), secret) {
		t.Fatal("the passphrase was written down")
	}
}

// askedElsewhere stands in for the new window, whose ssh asks through asker.
func askedElsewhere(t *testing.T, asker, question string) string {
	t.Helper()
	cmd := exec.Command(os.Args[0], question)
	cmd.Env = append(os.Environ(), remote.AskpassEnvVar+"="+asker)
	answer, _ := cmd.Output()
	return strings.TrimSpace(string(answer))
}

// Catches one attempt's question shown in another's dialog, its ssh given the
// other's answer, and a clean-up that takes the other's question away.
func TestARemoteWindowHasOneAttemptThatMayAsk(t *testing.T) {
	fastHostBackoff(t)
	a, _ := hosted(t)
	publish(t, a)
	ssh := newFakeSSH(t)
	link, _, r := remoteWindow(t, a)
	machine := link.machine
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	late, given := filepath.Join(ssh.dir, "late"), filepath.Join(ssh.dir, "given")
	ssh.does(t, fmt.Sprintf(`if [ -z "$SSH_ASKPASS" ]; then echo 'Permission denied (publickey).' >&2; exit 255; fi
while [ ! -e %q ]; do sleep 0.02; done
answer=$("$SSH_ASKPASS" "A: ") && echo "$answer" >> %q
exit 255`, late, given))
	ssh.drop(t)
	waitFor(t, "the refusal", func() bool { return strings.Contains(link.message(), "Permission denied") })
	question := func(want string) func() bool { return func() bool { return machine.View().Question == want } }
	retry := func() (gone func() bool) {
		before := len(ssh.runs())
		go machine.Retry()
		waitFor(t, "the retry", func() bool { return len(ssh.runs()) > before })
		pid, _ := strconv.Atoi(ssh.runs()[before])
		return func() bool { return errors.Is(syscall.Kill(pid, 0), syscall.ESRCH) }
	}

	gone := retry()
	answered := make(chan string, 1)
	machine.opener = scriptedOpener(func(_ context.Context, _, asker string) error {
		if !gone() {
			t.Error("the retry's ssh was still running beside the new connection's")
		}
		if err := os.WriteFile(late, nil, 0o600); err != nil {
			t.Error(err)
		}
		answered <- askedElsewhere(t, asker, "B: ")
		return errors.New("no B")
	})
	done := make(chan error, 1)
	go func() { done <- machine.Connect("b") }()
	waitFor(t, "B's question", question("B: "))
	for range 60 {
		if !question("B: ")() {
			t.Fatalf("B's dialog came to show %q", machine.View().Question)
		}
		time.Sleep(5 * time.Millisecond)
	}
	machine.Answer("for b")
	if got := <-answered; got != "for b" {
		t.Fatalf("B's ssh was answered %q", got)
	}
	if <-done; machine.View().Connecting {
		t.Fatal("the failed connection never ended")
	}

	for name, leave := range map[string]func(){
		"this computer": func() { _ = machine.Connect("") },
		"a new host":    func() { _ = machine.Connect("b") },
		"cancel":        machine.Cancel,
		"quit":          machine.quitWith(func() {}, r),
	} {
		gone := retry()
		waitFor(t, "A's question before "+name, question("A: "))
		machine.opener = scriptedOpener(func(context.Context, string, string) error {
			if !gone() || !question("")() {
				t.Errorf("%s opened a window with the retry still asking", name)
			}
			return errors.New("no window")
		})
		leave()
		waitFor(t, name+" to end the retry", func() bool { return gone() && question("")() })
	}

	started := make(chan struct{})
	machine.opener = scriptedOpener(func(ctx context.Context, _, _ string) error {
		close(started)
		<-ctx.Done()
		return ctx.Err()
	})
	go func() { done <- machine.Connect("b") }()
	<-started
	retry()
	if err := <-done; !errors.Is(err, context.Canceled) {
		t.Fatalf("Retry left the connection to B with %v", err)
	}
	waitFor(t, "A's question after Retry", question("A: "))
	if body, err := os.ReadFile(given); err == nil {
		t.Fatalf("A's ssh was answered %q", body)
	}
	machine.Cancel()
}

type lockedLog struct {
	mu sync.Mutex
	strings.Builder
}

func (l *lockedLog) Write(p []byte) (int, error) {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.Builder.Write(p)
}

func (l *lockedLog) String() string {
	l.mu.Lock()
	defer l.mu.Unlock()
	return l.Builder.String()
}
