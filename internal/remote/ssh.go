package remote

import (
	"bufio"
	"bytes"
	"context"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"strings"
	"syscall"
	"time"
)

const (
	// stopGrace is how long ssh has to end by itself once told to.
	stopGrace = 2 * time.Second

	stderrKept  = 4 << 10
	stderrLines = 15
)

// sshOptions beat the user's config, where a shared connection, a terminal or a
// command of its own would break the pipe.
var sshOptions = []string{
	"-T",
	"-o", "ControlMaster=no", "-o", "ControlPath=none",
	"-o", "RemoteCommand=none", "-o", "RequestTTY=no",
	"-o", "ClearAllForwardings=yes", "-o", "ForwardAgent=no", "-o", "ForwardX11=no",
	"-o", "ConnectTimeout=15", "-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=3",
	// Without an answer ssh sends an empty password, and servers count each one.
	"-o", "NumberOfPasswordPrompts=1",
}

// Open runs ssh to host and returns once the relay there has reached a daemon.
// Ending ctx stops an attempt. After that only Close ends the connection.
// asker is where Listen takes ssh's questions, or empty to have it ask none.
func Open(ctx context.Context, host, asker string) (net.Conn, error) {
	if host == "" || strings.HasPrefix(host, "-") {
		return nil, ErrNoHost
	}
	ours, theirs, err := socketPair()
	if err != nil {
		return nil, err
	}
	life, kill := context.WithCancel(context.Background())
	var stderr tail
	batch, env := "BatchMode=yes", []string(nil)
	if asker != "" {
		self, _ := os.Executable()
		batch, env = "BatchMode=no", append(os.Environ(), "SSH_ASKPASS="+self, "SSH_ASKPASS_REQUIRE=force", AskpassEnvVar+"="+asker)
	}
	cmd := exec.CommandContext(life, "ssh", append(append([]string{}, sshOptions...), "-o", batch, "--", host, loginRelay)...)
	cmd.Env = env
	cmd.Stdin, cmd.Stdout, cmd.Stderr = theirs, theirs, &stderr
	cmd.Cancel = func() error { return cmd.Process.Signal(syscall.SIGTERM) }
	cmd.WaitDelay = stopGrace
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
	if errors.As(err, &exit) && exitFormats[exit.ExitCode()] != "" {
		return fmt.Errorf(exitFormats[exit.ExitCode()], host)
	}
	if stderr == "" {
		return fmt.Errorf(silentFormat, host, err)
	}
	for _, words := range refusals {
		if strings.Contains(stderr, words) {
			return refusal{stderr}
		}
	}
	return errors.New(stderr)
}

// tail keeps the end of what ssh prints. Only cmd writes it, until Wait returns.
type tail struct{ kept []byte }

func (t *tail) Write(p []byte) (int, error) {
	t.kept = append(t.kept, p...)
	t.kept = t.kept[max(0, len(t.kept)-stderrKept):]
	return len(p), nil
}

func (t *tail) String() string {
	lines := strings.Split(strings.TrimSpace(strings.ReplaceAll(string(t.kept), "\r", "")), "\n")
	return strings.Join(lines[max(0, len(lines)-stderrLines):], "\n")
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
