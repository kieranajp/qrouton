package remote

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"sync"
	"sync/atomic"
	"time"

	"github.com/kieranajp/qrouton/internal/workbench"
)

const (
	controlPoll = 20 * time.Millisecond

	// sharedKept bounds what a host can make this process hold, and is far more
	// than ssh ever says.
	sharedKept = 1 << 20
)

// Shared is one sign-in that carries any number of relays.
type Shared struct {
	host, control string

	life   context.Context
	kill   context.CancelFunc
	exited chan struct{}
	err    error

	stderr tail
	up     atomic.Bool

	mu     sync.Mutex
	closed bool
	relays sync.WaitGroup
}

// SignIn runs ssh to host and returns once it can carry relays. Ending ctx stops
// only the attempt. ssh shares over a socket at control, replacing what is there.
// asker is where Listen takes ssh's questions, or empty to have it ask none.
// said gets all that ssh and its relays print as it arrives, and must not block.
func SignIn(ctx context.Context, host, control, asker string, said io.Writer) (*Shared, error) {
	if !Named(host) {
		return nil, ErrNoHost
	}
	// ssh will not share over a socket that a killed one left behind.
	if err := os.Remove(control); err != nil && !errors.Is(err, os.ErrNotExist) {
		return nil, err
	}
	s := &Shared{host: host, control: control, exited: make(chan struct{}), stderr: tail{size: sharedKept, said: said}}
	s.life, s.kill = context.WithCancel(context.Background())
	cmd := sshTo(s.life, host, asker, []string{"-N", "-M", "-S", control,
		"-o", "ControlPersist=no", "-o", "ForkAfterAuthentication=no"})
	cmd.Stderr = &s.stderr
	if err := cmd.Start(); err != nil {
		s.kill()
		return nil, err
	}
	go func() {
		err := cmd.Wait()
		err = explain(host, err, s.stderr.String())
		if s.up.Load() {
			err = accepted(err)
		}
		s.err = err
		// Before exited closes, because the next sign-in may use the same path.
		_ = os.Remove(control)
		s.kill()
		close(s.exited)
	}()
	if err := s.await(ctx); err != nil {
		return nil, err
	}
	return s, nil
}

// EndOrphan ends an ssh left sharing at control by a qrouton that was killed,
// which nothing else would. It keeps the socket of one that will not go, since
// that is the only way to find it.
func EndOrphan(ctx context.Context, host, control string) error {
	if workbench.Answered(control) {
		ctx, cancel := context.WithTimeout(ctx, stopGrace)
		defer cancel()
		_ = exec.CommandContext(ctx, "ssh", "-S", control, "-O", "exit", "--", host).Run()
		for workbench.Answered(control) {
			select {
			case <-ctx.Done():
				return fmt.Errorf("%w: %s", ErrOrphan, control)
			case <-time.After(controlPoll):
			}
		}
	}
	if err := os.Remove(control); !errors.Is(err, os.ErrNotExist) {
		return err
	}
	return nil
}

func (s *Shared) await(ctx context.Context) error {
	poll := time.NewTicker(controlPoll)
	defer poll.Stop()
	for {
		select {
		case <-ctx.Done():
			_ = s.Close()
			return ctx.Err()
		case <-s.exited:
			return s.err
		case <-poll.C:
			if workbench.Answered(s.control) {
				s.up.Store(true)
				// What it printed on the way in would not explain a later loss.
				s.stderr.forget()
				return nil
			}
		}
	}
}

// Relay returns once a relay on the host has reached a daemon. Ending ctx
// stops an attempt. After that Close on either ends the connection. A relay
// that fails as the sign-in is lost can say so before Done does.
func (s *Shared) Relay(ctx context.Context) (net.Conn, error) {
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return nil, net.ErrClosed
	}
	s.relays.Add(1)
	s.mu.Unlock()
	// Without the shared connection ssh would sign in again by itself. A proxy
	// that fails stops it.
	options := []string{"-S", s.control, "-o", "ControlMaster=no", "-o", "ProxyCommand=false",
		"-o", "ForkAfterAuthentication=no", "-o", "SessionType=default"}
	conn, err := join(ctx, s.life, s.host, "", options, &tail{size: sharedKept, said: s.stderr.said})
	if err != nil {
		s.relays.Done()
		select {
		case <-s.exited:
			if ctx.Err() == nil {
				return nil, s.err
			}
		default:
		}
		return nil, accepted(err)
	}
	go func() {
		<-conn.exited
		s.relays.Done()
	}()
	return conn, nil
}

// accepted is err once the host has let the user in, when words that look like
// a refusal are about something else.
func accepted(err error) error {
	if errors.Is(err, ErrRefused) {
		return &Failure{Text: err.Error()}
	}
	return err
}

// Done is closed once ssh has gone and its relays have been told to stop.
func (s *Shared) Done() <-chan struct{} { return s.exited }

// Err is why ssh went, in its own words where it had any. It is nil until Done.
func (s *Shared) Err() error {
	select {
	case <-s.exited:
		return s.err
	default:
		return nil
	}
}

// Close waits for ssh and every relay's ssh to go.
func (s *Shared) Close() error {
	s.mu.Lock()
	s.closed = true
	s.mu.Unlock()
	s.kill()
	<-s.exited
	s.relays.Wait()
	return nil
}
