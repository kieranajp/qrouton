package remote

import (
	"bufio"
	"bytes"
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"slices"
	"strings"
	"sync"
	"syscall"
	"time"
)

const (
	// stopGrace is how long ssh has to end by itself once told to.
	stopGrace = 2 * time.Second

	stderrKept  = 4 << 10
	stderrLines = 15
)

var (
	serverAliveInterval = 5
	serverAliveCountMax = 3
)

func SetKeepaliveForTest(interval, count int) func() {
	prevInterval, prevCount := serverAliveInterval, serverAliveCountMax
	serverAliveInterval, serverAliveCountMax = interval, count
	return func() {
		serverAliveInterval, serverAliveCountMax = prevInterval, prevCount
	}
}

// sshOptions beat the user's config, where a terminal or a command of its own
// would break the pipe.
var sshOptions = []string{
	"-T",
	"-o", "RemoteCommand=none", "-o", "RequestTTY=no",
	"-o", "ClearAllForwardings=yes", "-o", "ForwardAgent=no", "-o", "ForwardX11=no",
	"-o", "ConnectTimeout=15",
	// Without an answer ssh sends an empty password, and servers count each one.
	"-o", "NumberOfPasswordPrompts=1",
}

// unshared keeps ssh off a connection the user's config would share.
var unshared = []string{"-o", "ControlMaster=no", "-o", "ControlPath=none"}

// Open runs ssh to host and returns once the relay there has reached a daemon.
// Ending ctx stops an attempt. After that only Close ends the connection.
// asker is where Listen takes ssh's questions, or empty to have it ask none.
func Open(ctx context.Context, host, asker string) (net.Conn, error) {
	if !Named(host) {
		return nil, ErrNoHost
	}
	conn, err := join(ctx, context.Background(), host, asker, unshared, &tail{size: stderrKept, lines: stderrLines})
	if err != nil {
		return nil, err
	}
	return conn, nil
}

// Named reports whether ssh would take host as one, and not as an option.
func Named(host string) bool { return host != "" && !strings.HasPrefix(host, "-") }

// sshTo is an ssh that has not started. It is told to stop when life ends.
func sshTo(life context.Context, host, asker string, options []string, run ...string) *exec.Cmd {
	batch, env := "BatchMode=yes", []string(nil)
	if asker != "" {
		self, _ := os.Executable()
		batch, env = "BatchMode=no", append(os.Environ(), "SSH_ASKPASS="+self, "SSH_ASKPASS_REQUIRE=force", AskpassEnvVar+"="+asker)
	}
	keepalive := []string{
		"-o", fmt.Sprintf("ServerAliveInterval=%d", serverAliveInterval),
		"-o", fmt.Sprintf("ServerAliveCountMax=%d", serverAliveCountMax),
	}
	cmd := exec.CommandContext(life, "ssh", slices.Concat(sshOptions, keepalive, options, []string{"-o", batch, "--", host}, run)...)
	cmd.Env = env
	cmd.Cancel = func() error { return cmd.Process.Signal(syscall.SIGTERM) }
	cmd.WaitDelay = stopGrace
	return cmd
}

// join runs the relay on host and returns once it has reached a daemon. Ending
// ctx stops the attempt, and ending life stops the connection too.
func join(ctx, life context.Context, host, asker string, options []string, stderr *tail) (*connection, error) {
	ours, theirs, err := socketPair()
	if err != nil {
		return nil, err
	}
	life, kill := context.WithCancel(life)
	cmd := sshTo(life, host, asker, options, loginRelay)
	cmd.Stdin, cmd.Stdout, cmd.Stderr = theirs, theirs, stderr
	err = cmd.Start()
	// Held here too, ssh's end would never read as closed.
	_ = theirs.Close()
	if err != nil {
		kill()
		_ = ours.Close()
		return nil, err
	}
	conn := &connection{Conn: ours, reader: bufio.NewReader(ours), kill: kill, exited: make(chan struct{})}
	go func() {
		conn.err = cmd.Wait()
		close(conn.exited)
	}()
	stop := context.AfterFunc(ctx, kill)
	marked := conn.awaitMark()
	if !stop() {
		_ = conn.Close()
		return nil, ctx.Err()
	}
	if !marked {
		// Closing first ends an ssh that is still there.
		_ = conn.Conn.Close()
		<-conn.exited
		kill()
		return nil, explain(host, conn.err, stderr.String())
	}
	return conn, nil
}

type connection struct {
	net.Conn
	reader *bufio.Reader
	kill   context.CancelFunc
	exited chan struct{}
	err    error
}

func (c *connection) Read(p []byte) (int, error) { return c.reader.Read(p) }

// Close waits for ssh to go, so no caller leaves one behind as it exits.
func (c *connection) Close() error {
	err := c.Conn.Close()
	c.kill()
	<-c.exited
	return err
}

// awaitMark drops what the login shell prints before the relay's own line.
func (c *connection) awaitMark() bool {
	for {
		line, err := c.reader.ReadSlice('\n')
		if err == nil && string(bytes.TrimSpace(line)) == relayMark {
			return true
		}
		if err != nil && !errors.Is(err, bufio.ErrBufferFull) {
			return false
		}
	}
}

func explain(host string, err error, stderr string) error {
	var exit *exec.ExitError
	if errors.As(err, &exit) {
		if answer, ok := exitAnswers[exit.ExitCode()]; ok {
			return &Failure{Text: fmt.Sprintf(answer.format, host), Own: true, cause: answer.cause}
		}
	}
	if stderr == "" {
		return &Failure{Text: fmt.Sprintf(silentFormat, host, err), Own: true}
	}
	for _, refusal := range refusals {
		if strings.Contains(stderr, refusal.words) {
			return &Failure{Text: stderr, cause: refusal.cause}
		}
	}
	return &Failure{Text: stderr}
}

// tail keeps the last size bytes of what ssh prints, and shows the last lines
// of them, or all when lines is 0. said gets everything, if it is set.
type tail struct {
	size, lines int
	said        io.Writer

	mu   sync.Mutex
	kept []byte
}

func (t *tail) Write(p []byte) (int, error) {
	if t.said != nil {
		// A listener that has gone must not cost the error its words.
		_, _ = t.said.Write(p)
	}
	t.mu.Lock()
	defer t.mu.Unlock()
	t.kept = append(t.kept, p...)
	t.kept = t.kept[max(0, len(t.kept)-t.size):]
	return len(p), nil
}

func (t *tail) forget() {
	t.mu.Lock()
	defer t.mu.Unlock()
	t.kept = nil
}

func (t *tail) String() string {
	t.mu.Lock()
	defer t.mu.Unlock()
	lines := strings.Split(strings.TrimSpace(strings.ReplaceAll(string(t.kept), "\r", "")), "\n")
	if t.lines > 0 {
		lines = lines[max(0, len(lines)-t.lines):]
	}
	return strings.Join(lines, "\n")
}

// socketPair is a pipe both ways with deadlines at this end, which gRPC needs.
func socketPair() (net.Conn, *os.File, error) {
	syscall.ForkLock.RLock()
	fds, err := syscall.Socketpair(syscall.AF_UNIX, syscall.SOCK_STREAM, 0)
	if err == nil {
		syscall.CloseOnExec(fds[0])
		syscall.CloseOnExec(fds[1])
	}
	syscall.ForkLock.RUnlock()
	if err != nil {
		return nil, nil, err
	}
	ours, theirs := os.NewFile(uintptr(fds[0]), "ssh"), os.NewFile(uintptr(fds[1]), "ssh")
	defer ours.Close()
	conn, err := net.FileConn(ours)
	if err != nil {
		_ = theirs.Close()
		return nil, nil, err
	}
	return conn, theirs, nil
}
