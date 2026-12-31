package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/remote"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
	"google.golang.org/grpc/backoff"
)

const farHost = "forge"

type cachedKeyPair struct {
	host, hostPub, user, userPub string
}

var throwawayKeys = sync.OnceValues(func() (cachedKeyPair, error) {
	dir, err := os.MkdirTemp("", "qrouton-ssh-keys-*")
	if err != nil {
		return cachedKeyPair{}, err
	}
	defer os.RemoveAll(dir)
	gen := func(name string) (string, string, error) {
		path := filepath.Join(dir, name)
		if out, err := exec.Command("ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "throwaway", "-f", path).CombinedOutput(); err != nil {
			return "", "", fmt.Errorf("ssh-keygen %s: %w, %s", name, err, out)
		}
		priv, err := os.ReadFile(path)
		if err != nil {
			return "", "", err
		}
		pub, err := os.ReadFile(path + ".pub")
		if err != nil {
			return "", "", err
		}
		return string(priv), string(pub), nil
	}
	var kp cachedKeyPair
	if kp.host, kp.hostPub, err = gen("host"); err != nil {
		return cachedKeyPair{}, err
	}
	if kp.user, kp.userPub, err = gen("user"); err != nil {
		return cachedKeyPair{}, err
	}
	return kp, nil
})

// far is a second machine behind the real ssh: an install of its own, reached
// through sshd -i with throwaway keys and no listener.
type far struct {
	*install
	dir string
}

func newFar(t *testing.T) *far {
	t.Helper()
	sshd := "/usr/sbin/sshd"
	if _, err := os.Stat(sshd); err != nil {
		if os.Getenv("CI") != "" {
			t.Fatal("sshd is missing, so nothing tests the connection")
		}
		t.Skip("sshd is not installed")
	}
	f := &far{install: newInstall(t), dir: t.TempDir()}
	for _, name := range []string{"SSH_AUTH_SOCK", "SSH_ASKPASS", "SSH_ASKPASS_REQUIRE", "DISPLAY", "WAYLAND_DISPLAY"} {
		t.Setenv(name, "")
		_ = os.Unsetenv(name)
	}
	f.save(t, &config.Config{Root: f.root, Welcomed: true, Launch: map[string][]string{"codex": {f.script(t, "echoes", `n=0; while read -r line; do n=$((n+1)); echo "heard $line $n"; done`)}}})
	keys, err := throwawayKeys()
	if err != nil {
		t.Fatal(err)
	}
	f.write(t, "host", keys.host, 0o600)
	f.write(t, "host.pub", keys.hostPub, 0o600)
	f.write(t, "user", keys.user, 0o600)
	f.write(t, "user.pub", keys.userPub, 0o600)
	f.copyFile(t, "user.pub", "authorized", "")
	f.copyFile(t, "host.pub", "known", farHost+" ")

	f.script(t, "home/bin/qrouton", fmt.Sprintf(`echo $$ >> %q; exec %q "$@"`, f.path("relays"), f.ports.bin))
	f.profile(t, "")
	t.Cleanup(func() {
		if t.Failed() {
			said, _ := os.ReadFile(f.path("sshd.log"))
			t.Logf("sshd said:\n%s", said)
		}
	})
	far := []string{"HOME=" + f.path("home"), "SHELL=/bin/sh", runMainEnvVar + "=1", socketRootEnvVar + "=" + f.sockets}
	for _, name := range []string{"XDG_CONFIG_HOME", "XDG_CACHE_HOME"} {
		far = append(far, name+"="+os.Getenv(name))
	}
	if gorace := os.Getenv("GORACE"); gorace != "" {
		far = append(far, fmt.Sprintf("%q", "GORACE="+gorace))
	}
	f.write(t, "sshd_config", "HostKey "+f.path("host")+"\nAuthorizedKeysFile "+f.path("authorized")+
		"\nLogLevel DEBUG\nUsePAM no\nStrictModes no\nPidFile none\nPermitUserRC no\nPrintMotd no\nPasswordAuthentication no\nKbdInteractiveAuthentication no\nSetEnv "+strings.Join(far, " ")+"\n", 0o600)
	f.config(t, "")
	f.write(t, "bin/ssh", fmt.Sprintf("#!/bin/sh\necho $$ >> %q\nexec /usr/bin/ssh -F %q \"$@\"\n", f.path("sshs"), f.path("ssh_config")), 0o755)
	t.Setenv("PATH", f.path("bin")+string(os.PathListSeparator)+os.Getenv("PATH"))
	return f
}

// needsSession skips a test that signs in. macOS's sshd opens an audit session
// for each login, which fails without root, and over a pipe even with it.
func needsSession(t *testing.T) {
	t.Helper()
	if runtime.GOOS == "darwin" {
		t.Skip("macOS's sshd cannot open a session over a pipe")
	}
}

func (f *far) path(name string) string { return filepath.Join(f.dir, name) }

func (f *far) write(t *testing.T, name, body string, mode os.FileMode) string {
	t.Helper()
	path := f.path(name)
	if err := errors.Join(os.MkdirAll(filepath.Dir(path), 0o700), os.WriteFile(path, []byte(body), mode)); err != nil {
		t.Fatal(err)
	}
	return path
}

func (f *far) script(t *testing.T, name, body string) string {
	t.Helper()
	return f.write(t, name, "#!/bin/sh\n"+body+"\n", 0o755)
}

func (f *far) copyFile(t *testing.T, from, to, prefix string) {
	t.Helper()
	body, err := os.ReadFile(f.path(from))
	if err != nil {
		t.Fatal(err)
	}
	f.write(t, to, prefix+string(body), 0o600)
}

func (f *far) keygen(t *testing.T, name, passphrase string) {
	t.Helper()
	if out, err := exec.Command("ssh-keygen", "-q", "-t", "ed25519", "-N", passphrase, "-C", "throwaway", "-f", f.path(name)).CombinedOutput(); err != nil {
		t.Fatalf("ssh-keygen: %v, %s", err, out)
	}
}

// profile is what the far login shell reads, after extra.
func (f *far) profile(t *testing.T, extra string) {
	t.Helper()
	f.write(t, "home/.profile", extra+"\nPATH="+f.path("home/bin")+":$PATH\n", 0o600)
}

// config is the near side's ssh config, starting with extra.
func (f *far) config(t *testing.T, extra string) {
	t.Helper()
	f.write(t, "ssh_config", "Host *\n"+extra+"\nProxyCommand /usr/sbin/sshd -i -E "+f.path("sshd.log")+" -f "+f.path("sshd_config")+"\nIdentityFile "+f.path("user")+
		"\nIdentitiesOnly yes\nIdentityAgent none\nUserKnownHostsFile "+f.path("known")+"\nGlobalKnownHostsFile none\n", 0o600)
}

// pids are what a script on either side recorded as it started.
func (f *far) pids(name string) (pids []int) {
	body, _ := os.ReadFile(f.path(name))
	for field := range strings.FieldsSeq(string(body)) {
		pid, _ := strconv.Atoi(field)
		pids = append(pids, pid)
	}
	return pids
}

func (f *far) allGone(t *testing.T) {
	t.Helper()
	eventually(t, "every ssh and relay to end", func() bool {
		for _, pid := range append(f.pids("sshs"), f.pids("relays")...) {
			if !gone(pid) {
				return false
			}
		}
		return true
	})
}

// lone is a connection with a sign-in of its own, which ends with it.
type lone struct {
	net.Conn
	shared *remote.Shared
}

func (l lone) Close() error { return errors.Join(l.Conn.Close(), l.shared.Close()) }

func (f *far) open(ctx context.Context, host, asker string) (net.Conn, error) {
	shared, err := remote.SignIn(ctx, host, f.control(), asker, io.Discard)
	if err != nil {
		return nil, err
	}
	conn, err := shared.Relay(ctx)
	if err != nil {
		return nil, errors.Join(err, shared.Close())
	}
	return lone{conn, shared}, nil
}

func (f *far) dial(t *testing.T) *grpc.ClientConn {
	t.Helper()
	conn, err := api.Dial(func(ctx context.Context) (net.Conn, error) { return f.open(ctx, farHost, "") },
		grpc.ConnectParams{Backoff: backoff.Config{BaseDelay: 50 * time.Millisecond, Multiplier: 1, MaxDelay: 50 * time.Millisecond}, MinConnectTimeout: processWait})
	if err != nil {
		t.Fatal(err)
	}
	return conn
}

func (f *far) refuses(t *testing.T) error {
	t.Helper()
	conn, err := f.open(t.Context(), farHost, "")
	if err == nil {
		_ = conn.Close()
		t.Fatal("the connection worked")
	}
	f.allGone(t)
	return err
}

// Catches a relay or an ssh option that breaks gRPC, a dropped link that ends
// the agent or loses the client its place, and an ssh left behind by a close.
func TestARemoteClientWorksThroughSSHAndSurvivesADroppedLink(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	f.start(t)
	raw := f.dial(t)
	conn, stream := attached(t, raw)
	typed := f.runAgent(t, conn)
	agent := agentPID(t)
	terminals := qroutonv1.NewTerminalServiceClient(conn)

	typed.Data = []byte("before\n")
	if _, err := terminals.Write(t.Context(), typed); err != nil {
		t.Fatal(err)
	}
	heard(t, stream, "heard before 1")

	if err := syscall.Kill(f.pids("sshs")[0], syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	for ended := error(nil); ended == nil; {
		_, ended = stream.Recv()
	}
	eventually(t, "the relay to follow its ssh", func() bool { return gone(f.pids("relays")[0]) })

	resumed, err := qroutonv1.NewEventServiceClient(conn).Subscribe(t.Context(), &qroutonv1.SubscribeRequest{Session: new(string)}, grpc.WaitForReady(true))
	if err != nil {
		t.Fatal(err)
	}
	if header, err := resumed.Header(); err != nil || header == nil {
		t.Fatalf("the same client id was refused: %v, %v", header, err)
	}
	if _, err := terminals.Attach(t.Context(), &qroutonv1.AttachRequest{TerminalId: typed.TerminalId}); err != nil {
		t.Fatal(err)
	}
	typed.Data = []byte("after\n")
	if _, err := terminals.Write(t.Context(), typed); err != nil {
		t.Fatalf("the client lost the terminal it held: %v", err)
	}
	heard(t, resumed, "heard after 2")
	if signIns := f.acceptedSignIns(); gone(agent) || signIns != 2 {
		t.Fatalf("the agent ended, %v, or ssh signed in %d times", gone(agent), signIns)
	}
	_ = raw.Close()
	f.allGone(t)
	if gone(agent) {
		t.Fatal("closing the window ended the agent")
	}
}

func heard(t *testing.T, stream grpc.ServerStreamingClient[qroutonv1.SubscribeResponse], want string) {
	t.Helper()
	for seen := ""; !strings.Contains(seen, want); {
		resp, err := stream.Recv()
		if err != nil {
			t.Fatalf("no %q before %v", want, err)
		}
		seen += string(resp.GetEvent().GetTerminalOutput().GetData())
	}
}

// Catches a relay that starts a daemon nobody asked for.
func TestARemoteWithNoDaemonSaysSoAndStartsNone(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	if err := f.refuses(t); !strings.Contains(err.Error(), "qrouton possess") || !strings.Contains(err.Error(), farHost) || errors.Is(err, remote.ErrRefused) {
		t.Fatalf("with no daemon = %v", err)
	}
	if _, ok := daemonSocket(); ok {
		t.Fatal("the relay started a daemon")
	}
}

// Catches a failure that hides ssh's own words, and a refused sign-in that is
// not marked as one, which would be repeated until the host blocks the address.
func TestARemoteSaysWhyItCannotBeReached(t *testing.T) {
	for _, tc := range []struct {
		name    string
		spoil   func(*testing.T, *far)
		want    string
		refused bool
	}{
		{"unknown host key", func(t *testing.T, f *far) { f.write(t, "known", "", 0o600) }, "Host key verification failed", true},
		{"refused key", func(t *testing.T, f *far) { f.write(t, "authorized", "", 0o600) }, "Permission denied", true},
		{"no qrouton", func(t *testing.T, f *far) {
			needsSession(t)
			f.write(t, "home/.profile", "PATH=/usr/bin:/bin\n", 0o600)
		}, "login shell cannot find qrouton", false},
		{"older qrouton", func(t *testing.T, f *far) { needsSession(t); f.script(t, "home/bin/qrouton", "exit 3") }, "too old", false},
		{"dead proxy", func(t *testing.T, f *far) { f.config(t, "ProxyCommand /bin/false") }, "", false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			f := newFar(t)
			tc.spoil(t, f)
			if err := f.refuses(t); !strings.Contains(err.Error(), tc.want) || errors.Is(err, remote.ErrRefused) != tc.refused {
				t.Fatalf("got %v, refused %v", err, errors.Is(err, remote.ErrRefused))
			}
		})
	}
}

// Catches the user's own ssh config, or a chatty login shell, breaking the pipe.
func TestARemoteIgnoresTheUsersConfigAndLoginNoise(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	f.start(t)
	f.config(t, "RemoteCommand echo hijacked\nRequestTTY force\nControlMaster auto\nControlPath "+f.path("control")+"\nControlPersist 60\nForwardAgent yes\nLocalForward 127.0.0.1:1 127.0.0.1:2\nExitOnForwardFailure yes")
	f.profile(t, `echo welcome; echo; printf 'no newline'; echo trouble >&2`)
	attached(t, f.dial(t))
	if _, err := os.Stat(f.path("control")); err == nil {
		t.Fatal("ssh shared its connection")
	}
}

// Catches a cancelled attempt that leaves ssh waiting on a host that never answers.
func TestARemoteAttemptEndsWhenCancelled(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	f.profile(t, "touch "+f.path("waiting")+"; sleep 10")
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	go func() {
		for ctx.Err() == nil {
			if _, err := os.Stat(f.path("waiting")); err == nil {
				cancel()
			}
			time.Sleep(10 * time.Millisecond)
		}
	}()
	began := time.Now()
	if _, err := f.open(ctx, farHost, ""); !errors.Is(err, context.Canceled) || time.Since(began) > 5*time.Second {
		t.Fatalf("a cancelled attempt = %v after %v", err, time.Since(began))
	}
	f.allGone(t)
}

// Catches a host's Quit and restart that leaves the window on the old daemon.
func TestARemoteRelaunchReconnects(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	first := f.start(t)
	retired := f.pid(t)

	conn, stream := attached(t, f.dial(t))
	instance := helloFrom(t, conn)
	f.save(t, &config.Config{Root: t.TempDir(), Welcomed: true})
	if _, err := qroutonv1.NewSettingsServiceClient(conn).Relaunch(t.Context(), &qroutonv1.SettingsServiceRelaunchRequest{}); err != nil {
		t.Fatal(err)
	}
	for ended := error(nil); ended == nil; {
		_, ended = stream.Recv()
	}
	eventually(t, "the next daemon to answer", func() bool {
		next := helloFrom(t, conn)
		return next != "" && next != instance
	})
	if signIns := f.acceptedSignIns(); signIns != 2 {
		t.Fatalf("ssh signed in %d times, want once for each daemon", signIns)
	}
	eventually(t, "the old daemon to go", func() bool { return !workbench.Answered(first) })
	if f.pid(t) == retired {
		t.Fatal("the host kept its old daemon")
	}
}

// helloFrom is the daemon that answers, or empty while one is on its way out.
func helloFrom(t *testing.T, conn grpc.ClientConnInterface) string {
	t.Helper()
	hello, _ := qroutonv1.NewWorkbenchServiceClient(conn).Hello(t.Context(), &qroutonv1.HelloRequest{Protocol: api.ProtocolVersion}, grpc.WaitForReady(true))
	return hello.GetInstanceId()
}

// asked answers ssh's questions in order and keeps what they were.
type asked struct {
	questions []string
	answers   []string
}

func (a *asked) ask(_ context.Context, question string) (string, bool) {
	a.questions = append(a.questions, question)
	if len(a.questions) > len(a.answers) {
		return "", false
	}
	return a.answers[len(a.questions)-1], true
}

// signIn is one attempt that may ask, with nothing left of it afterwards but its connection.
func (f *far) signIn(t *testing.T, answers ...string) ([]string, error) {
	t.Helper()
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	user := &asked{answers: answers}
	asker, stop, err := remote.Listen(ctx, func(ctx context.Context, question string) (string, bool) {
		answer, ok := user.ask(ctx, question)
		if !ok {
			cancel()
		}
		return answer, ok
	})
	if err != nil {
		t.Fatal(err)
	}
	conn, err := f.open(ctx, farHost, asker)
	stop()
	if _, left := os.Stat(asker); left == nil {
		t.Error("the attempt left its socket behind")
	}
	if err == nil {
		_ = conn.Close()
	}
	f.allGone(t)
	return user.questions, err
}

const testPassphrase = "throwaway-open-sesame"

// Catches questions lost, repeated or out of order, an attempt that outlives a
// cancel, a way past a changed host key, and a passphrase in a log or an error.
func TestSigningIn(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	f.start(t)
	logged := &lockedBuffer{}
	log.SetOutput(logged)
	t.Cleanup(func() { log.SetOutput(os.Stderr) })
	quiet := func(err error) {
		t.Helper()
		sshd, _ := os.ReadFile(f.path("sshd.log"))
		if strings.Contains(fmt.Sprint(err, logged.String(), string(sshd)), testPassphrase) {
			t.Fatal("the passphrase was written down")
		}
	}
	if err := errors.Join(os.Remove(f.path("user")), os.Remove(f.path("user.pub")), os.Remove(f.path("known"))); err != nil {
		t.Fatal(err)
	}
	f.keygen(t, "user", testPassphrase)
	f.copyFile(t, "user.pub", "authorized", "")

	questions, err := f.signIn(t, "yes")
	if quiet(err); !errors.Is(err, context.Canceled) || len(questions) != 2 {
		t.Fatalf("a cancelled sign-in = %v after %d questions", err, len(questions))
	}
	if err := os.Remove(f.path("known")); err != nil {
		t.Fatal(err)
	}
	questions, err = f.signIn(t, "yes", testPassphrase)
	if quiet(err); err != nil || len(questions) != 2 || !strings.Contains(questions[0], "(yes/no") || !strings.Contains(questions[1], "passphrase") {
		t.Fatalf("a first sign-in = %v after %q", err, questions)
	}
	questions, err = f.signIn(t, testPassphrase)
	if quiet(err); err != nil || len(questions) != 1 {
		t.Fatalf("a second sign-in = %v after %q", err, questions)
	}
	// ssh would send a server an empty password each time its question went unanswered.
	if questions, err = f.signIn(t, "wrong", "wrong"); !errors.Is(err, remote.ErrRefused) || len(questions) != 1 {
		t.Fatalf("a wrong passphrase = %v after %q", err, questions)
	}
	if err := f.refuses(t); !errors.Is(err, remote.ErrRefused) {
		t.Fatalf("an attempt that may not ask = %v", err)
	}

	f.keygen(t, "other", "")
	f.copyFile(t, "other.pub", "known", farHost+" ")
	questions, err = f.signIn(t, "yes", testPassphrase)
	if quiet(err); err == nil || !strings.Contains(err.Error(), "REMOTE HOST IDENTIFICATION HAS CHANGED") || !errors.Is(err, remote.ErrRefused) || len(questions) != 0 {
		t.Fatalf("a changed host key = %v after %q", err, questions)
	}
}

// control is a path short enough for a socket on macOS, with room for the
// suffix ssh adds while it makes one.
func (f *far) control() string { return filepath.Join(f.sockets, "shared.ctl") }

// share signs in once with no questions, for relays to use.
func (f *far) share(t *testing.T) *remote.Shared {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), processWait)
	defer cancel()
	shared, err := remote.SignIn(ctx, farHost, f.control(), "", io.Discard)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = shared.Close() })
	return shared
}

func relayed(t *testing.T, shared *remote.Shared) net.Conn {
	t.Helper()
	conn, err := shared.Relay(t.Context())
	if err != nil {
		t.Fatal(err)
	}
	return conn
}

func (f *far) dialShared(t *testing.T, shared *remote.Shared) *grpc.ClientConn {
	t.Helper()
	conn, err := api.Dial(shared.Relay, grpc.ConnectParams{Backoff: backoff.DefaultConfig, MinConnectTimeout: processWait})
	if err != nil {
		t.Fatal(err)
	}
	return conn
}

func (f *far) acceptedSignIns() int {
	said, _ := os.ReadFile(f.path("sshd.log"))
	return strings.Count(string(said), "Accepted publickey for ")
}

// Catches a sign-in, and so a password, asked for by each window on a host.
func TestSharedRelaysCarryGRPCAtOnceOverOneSignIn(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	f.start(t)
	shared := f.share(t)
	one, first := attached(t, f.dialShared(t, shared))
	two, second := attached(t, f.dialShared(t, shared))

	typed := f.runAgent(t, one)
	if _, err := qroutonv1.NewSessionServiceClient(two).Show(t.Context(), &qroutonv1.SessionServiceShowRequest{Slug: "octopus"}); err != nil {
		t.Fatal(err)
	}
	if _, err := qroutonv1.NewTerminalServiceClient(two).Attach(t.Context(), &qroutonv1.AttachRequest{TerminalId: typed.TerminalId}); err != nil {
		t.Fatal(err)
	}
	typed.Data = []byte("both\n")
	if _, err := qroutonv1.NewTerminalServiceClient(one).Write(t.Context(), typed); err != nil {
		t.Fatal(err)
	}
	heard(t, first, "heard both 1")
	heard(t, second, "heard both 1")

	if signIns, relays := f.acceptedSignIns(), len(f.pids("relays")); signIns != 1 || relays != 2 {
		t.Fatalf("%d relays took %d sign-ins, want 2 over 1", relays, signIns)
	}
}

// Catches sharing that hides why a host failed, or passes off a login shell's
// words as a refused sign-in, which would stop every later attempt.
func TestSharedRelaySaysWhyTheHostFailed(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	shared := f.share(t)
	fails := func(want string) {
		t.Helper()
		conn, err := shared.Relay(t.Context())
		if err == nil {
			_ = conn.Close()
			t.Fatal("the relay worked")
		}
		if !strings.Contains(err.Error(), want) || errors.Is(err, remote.ErrRefused) || shared.Err() != nil {
			t.Fatalf("got %v, refused %v, and the sign-in ended with %v", err, errors.Is(err, remote.ErrRefused), shared.Err())
		}
	}
	fails("Run qrouton possess there")
	f.script(t, "home/bin/qrouton", "echo Permission denied >&2; exit 1")
	fails("Permission denied")
}

// Catches a relay whose ssh signs in again by itself, unseen, once the
// connection it should share has gone.
func TestSharedRelayNeverSignsInAgain(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	f.start(t)
	refuses := func(shared *remote.Shared) {
		t.Helper()
		conn, err := shared.Relay(t.Context())
		if err == nil {
			_ = conn.Close()
		}
		if signIns := f.acceptedSignIns(); err == nil || errors.Is(err, remote.ErrRefused) || signIns != 1 {
			t.Fatalf("a relay with nothing to share = %v after %d sign-ins", err, signIns)
		}
	}
	shared := f.share(t)
	if err := os.Remove(f.control()); err != nil {
		t.Fatal(err)
	}
	refuses(shared)
	if err := syscall.Kill(f.pids("sshs")[0], syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	<-shared.Done()
	refuses(shared)
	if _, err := shared.Relay(t.Context()); err == nil || err.Error() != shared.Err().Error() {
		t.Fatalf("a relay after the sign-in ended says %v, want %v", err, shared.Err())
	}
}

// Catches a host that stays unreachable after qrouton or ssh has crashed.
func TestSharedSignInReplacesALeftoverSocket(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	f.start(t)
	left, err := net.ListenUnix("unix", &net.UnixAddr{Name: f.control(), Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	left.SetUnlinkOnClose(false)
	if err := left.Close(); err != nil {
		t.Fatal(err)
	}
	shared := f.share(t)
	relayed(t, shared)
	if err := syscall.Kill(f.pids("sshs")[0], syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	<-shared.Done()
	if _, err := os.Lstat(f.control()); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("a killed ssh left its socket: %v", err)
	}
	relayed(t, f.share(t))
}

// Catches the user's own shared connection being used, or closed with ours,
// and config that sends the shared ssh to the background or runs another command.
func TestSharedIgnoresTheUsersConnectionAndConfig(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	f.start(t)
	theirs := filepath.Join(f.sockets, "user.ctl")
	f.config(t, "ControlMaster auto\nControlPath "+theirs+"\nControlPersist 60\nLocalForward 127.0.0.1:1 127.0.0.1:2\nExitOnForwardFailure yes")
	user := exec.Command("ssh", "-N", "-o", "ClearAllForwardings=yes", "-o", "ControlPersist=no", farHost)
	if err := user.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = user.Process.Kill(); _ = user.Wait() })
	eventually(t, "the user's own connection", func() bool { return workbench.Answered(theirs) })
	f.config(t, "ControlMaster auto\nControlPath "+theirs+"\nControlPersist 60\nForkAfterAuthentication yes\nSessionType subsystem\nRemoteCommand echo hijacked\nRequestTTY force\nForwardAgent yes\nLocalForward 127.0.0.1:1 127.0.0.1:2\nExitOnForwardFailure yes")

	shared := f.share(t)
	attached(t, f.dialShared(t, shared))
	if signIns := f.acceptedSignIns(); signIns != 2 {
		t.Fatalf("%d sign-ins, want the user's and ours", signIns)
	}
	select {
	case <-shared.Done():
		t.Fatalf("our ssh left its process: %v", shared.Err())
	default:
	}
	_ = shared.Close()
	// By its socket, since an ssh that went to the background has a new pid.
	if out, err := exec.Command("ps", "-A", "-ww", "-o", "args=").Output(); err != nil || strings.Contains(string(out), f.control()) {
		t.Fatalf("Close left an ssh in the background, or ps failed: %v", err)
	}
	if gone(user.Process.Pid) || !workbench.Answered(theirs) {
		t.Fatal("closing ours ended the user's own connection")
	}
}

// Catches lost keepalives, which leave every window waiting on a dead link.
func TestSharedRelayEndsWhenTheHostFreezes(t *testing.T) {
	needsSession(t)
	t.Cleanup(remote.SetKeepaliveForTest(1, 2))
	f := newFar(t)
	f.start(t)
	shared := f.share(t)
	conn := relayed(t, shared)
	ended := make(chan struct{})
	go func() {
		defer close(ended)
		_, _ = io.Copy(io.Discard, conn)
	}()
	frozen := descendants(t, f.pids("sshs")[0])
	if len(frozen) < 3 {
		t.Fatalf("found %v below ssh, want an sshd, its session and the relay", frozen)
	}
	t.Cleanup(func() { signalAll(t, syscall.SIGKILL, frozen) })
	signalAll(t, syscall.SIGSTOP, frozen)
	select {
	case <-ended:
	case <-time.After(processWait):
		t.Fatal("a relay outlived a frozen host")
	}
	<-shared.Done()
	if err := shared.Err(); !strings.Contains(err.Error(), "not responding") {
		t.Fatalf("the lost link says %v", err)
	}
}

// descendants are the processes below pid, which the test's own ssh started.
func descendants(t *testing.T, pid int) (below []int) {
	t.Helper()
	out, err := exec.Command("ps", "-A", "-o", "pid=,ppid=").Output()
	if err != nil {
		t.Fatal(err)
	}
	children := map[int][]int{}
	for line := range strings.Lines(string(out)) {
		var child, parent int
		if _, err := fmt.Sscan(line, &child, &parent); err != nil {
			t.Fatal(err)
		}
		children[parent] = append(children[parent], child)
	}
	for next := children[pid]; len(next) > 0; next = next[1:] {
		below = append(below, next[0])
		next = append(next, children[next[0]]...)
	}
	return below
}

func signalAll(t *testing.T, signal syscall.Signal, pids []int) {
	t.Helper()
	for _, pid := range pids {
		if pid <= 1 {
			t.Fatalf("refusing to signal %d", pid)
		}
		if err := syscall.Kill(pid, signal); err != nil && !errors.Is(err, syscall.ESRCH) {
			t.Fatal(err)
		}
	}
}

// Catches a process or socket left behind when the last window on a host goes.
func TestSharedCloseLeavesNothing(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	f.start(t)
	_ = f.share(t).Close()
	if !gone(f.pids("sshs")[0]) {
		t.Fatal("Close returned before the shared ssh had gone")
	}
	shared := f.share(t)
	relayed(t, shared)
	_ = relayed(t, shared).Close()
	relayed(t, shared)
	eventually(t, "the closed relay to end alone", func() bool { return gone(f.pids("relays")[1]) })
	if gone(f.pids("relays")[0]) || gone(f.pids("relays")[2]) {
		t.Fatal("closing one relay ended another")
	}
	f.write(t, "bin/ssh", fmt.Sprintf("#!/bin/sh\ntrap : TERM\necho $$ >> %q\n/usr/bin/ssh -F %q \"$@\"\nsleep 0.3\n", f.path("sshs"), f.path("ssh_config")), 0o755)
	relayed(t, shared)
	_ = shared.Close()
	for _, pid := range f.pids("sshs") {
		if !gone(pid) {
			t.Fatalf("Close returned before ssh %d had gone", pid)
		}
	}
	f.allGone(t)
	if _, err := os.Lstat(f.control()); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("Close left the socket: %v", err)
	}
	if _, err := shared.Relay(t.Context()); !errors.Is(err, net.ErrClosed) || len(f.pids("sshs")) != 6 {
		t.Fatalf("a relay after Close = %v with %d ssh runs", err, len(f.pids("sshs")))
	}
	_ = shared.Close()
}

// Catches a relay that asks again, and a refused sign-in not marked as one.
func TestSharedSignInAsksOnlyOnce(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	f.start(t)
	if err := errors.Join(os.Remove(f.path("user")), os.Remove(f.path("user.pub"))); err != nil {
		t.Fatal(err)
	}
	f.keygen(t, "user", testPassphrase)
	f.copyFile(t, "user.pub", "authorized", "")
	for _, answer := range []string{"wrong", testPassphrase} {
		user := &asked{answers: []string{answer}}
		asker, stop, err := remote.Listen(t.Context(), user.ask)
		if err != nil {
			t.Fatal(err)
		}
		shared, err := remote.SignIn(t.Context(), farHost, f.control(), asker, io.Discard)
		if err == nil {
			t.Cleanup(func() { _ = shared.Close() })
			relayed(t, shared)
			relayed(t, shared)
		}
		stop()
		if answer == "wrong" && !errors.Is(err, remote.ErrRefused) || answer != "wrong" && err != nil || len(user.questions) != 1 {
			t.Fatalf("answering %q = %v after %q", answer, err, user.questions)
		}
	}
}

// Catches a cancelled sign-in that leaves ssh waiting on a host that never answers.
func TestSharedSignInEndsWhenCancelled(t *testing.T) {
	f := newFar(t)
	f.config(t, "ProxyCommand sleep 30")
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	go func() {
		for len(f.pids("sshs")) == 0 && ctx.Err() == nil {
			time.Sleep(10 * time.Millisecond)
		}
		cancel()
	}()
	if _, err := remote.SignIn(ctx, farHost, f.control(), "", io.Discard); !errors.Is(err, context.Canceled) || !gone(f.pids("sshs")[0]) {
		t.Fatalf("a cancelled sign-in = %v", err)
	}
}

// Catches ssh's words cut short, or lost with a listener that has gone.
func TestSharedSignInPassesOnAllThatSSHSays(t *testing.T) {
	f := newFar(t)
	var long strings.Builder
	for n := range 1000 {
		fmt.Fprintf(&long, "line %d of what the proxy says\n", n)
	}
	f.write(t, "words", long.String(), 0o600)
	f.config(t, "ProxyCommand sh -c 'cat "+f.path("words")+" >&2; exit 1'")
	said := &lockedBuffer{}
	_, err := remote.SignIn(t.Context(), farHost, f.control(), "", said)
	if err == nil || !strings.Contains(err.Error(), strings.TrimSpace(long.String())) || !strings.HasPrefix(said.String(), long.String()) {
		t.Fatalf("ssh's words were cut to %v, and %q passed on", err, said)
	}
	read, write := io.Pipe()
	_ = read.Close()
	if _, err := remote.SignIn(t.Context(), farHost, f.control(), "", write); err == nil || !strings.Contains(err.Error(), strings.TrimSpace(long.String())) {
		t.Fatalf("with nobody listening ssh's words were cut to %v", err)
	}
	for _, host := range []string{"", "-oProxyCommand=true"} {
		if _, err := remote.SignIn(t.Context(), host, f.control(), "", said); !errors.Is(err, remote.ErrNoHost) {
			t.Fatalf("host %q = %v", host, err)
		}
	}
}

// Catches ssh's words held back until it ends, and those from the sign-in used
// to explain a later loss or to call it a refusal, which would stop every retry.
func TestSharedLostSignInSaysOnlyWhy(t *testing.T) {
	needsSession(t)
	f := newFar(t)
	proxy := f.script(t, "proxy", fmt.Sprintf(`echo early: Permission denied >&2
(n=0; while [ ! -e %q ] && [ $n -lt 300 ]; do sleep 0.1; n=$((n+1)); done; echo late: Permission denied >&2) &
exec /usr/sbin/sshd -i -E %q -f %q`, f.path("late"), f.path("sshd.log"), f.path("sshd_config")))
	f.config(t, "ProxyCommand "+proxy)
	said := &lockedBuffer{}
	ctx, cancel := context.WithTimeout(t.Context(), processWait)
	defer cancel()
	shared, err := remote.SignIn(ctx, farHost, f.control(), "", said)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = shared.Close() })
	if !strings.Contains(said.String(), "early") {
		t.Fatalf("a sign-in that worked passed on %q", said)
	}
	f.write(t, "late", "", 0o600)
	eventually(t, "the later words", func() bool { return strings.Contains(said.String(), "late") })
	if err := syscall.Kill(f.pids("sshs")[0], syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
	<-shared.Done()
	if err := shared.Err(); err == nil || errors.Is(err, remote.ErrRefused) || strings.Contains(err.Error(), "early") || !strings.Contains(err.Error(), "late") {
		t.Fatalf("a killed link says %v", err)
	}
}
