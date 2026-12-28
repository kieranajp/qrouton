package link

import (
	"context"
	"errors"
	"fmt"
	"net"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/remote"
	"google.golang.org/grpc"
	"google.golang.org/grpc/backoff"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"
)

const (
	clientName = "qrouton connect"
	// relayGrace is how long a lost sign-in may take to say so after its relay does.
	relayGrace = 500 * time.Millisecond
)

type failure struct {
	reason Reason
	text   string
	own    bool
	build  string
}

func (f *failure) event(state State) Event {
	return Event{Kind: KindState, State: state, Build: f.build, Reason: f.reason, Text: f.text, Own: f.own}
}

// describe gives a failure its reason, or otherwise when ssh ran and said
// nothing that has one.
func describe(otherwise Reason, err error) *failure {
	f := &failure{text: err.Error(), own: true}
	var ended *remote.Failure
	if errors.As(err, &ended) {
		f.reason, f.own = otherwise, ended.Own
	}
	switch {
	case errors.Is(err, remote.ErrHostKey):
		f.reason = HostKey
	case errors.Is(err, remote.ErrRefused):
		f.reason = Refused
	case errors.Is(err, remote.ErrNoDaemon):
		f.reason = NoDaemon
	case errors.Is(err, remote.ErrNotFound):
		f.reason = NotFound
	case errors.Is(err, remote.ErrTooOld):
		f.reason = Version
	}
	return f
}

// attempt signs in unless shared still works, and says Hello to the daemon. It
// returns the sign-in that is left, which may have no daemon behind it.
func (s *server) attempt(ctx context.Context, t *try, shared *remote.Shared) (*remote.Shared, string, *failure) {
	if shared != nil {
		build, failed := s.greet(ctx, shared)
		if failed == nil || failed.reason != Lost || ctx.Err() != nil {
			return shared, build, failed
		}
		// It died unnoticed, as in a laptop's sleep, which must not use up a try.
	}
	shared, err := s.signIn(ctx, t)
	if err != nil {
		return nil, "", s.explain(err, Unreachable, Unreachable)
	}
	build, failed := s.greet(ctx, shared)
	if failed != nil && failed.reason == Lost {
		return nil, "", failed
	}
	return shared, build, failed
}

// greet says Hello, and gives a failure the reason Lost if ssh went meanwhile.
func (s *server) greet(ctx context.Context, shared *remote.Shared) (string, *failure) {
	build, err := s.hello(ctx, shared)
	if err == nil {
		return build, nil
	}
	if ctx.Err() == nil && !answered(err) {
		select {
		case <-shared.Done():
			return "", describe(Lost, shared.Err())
		case <-time.After(relayGrace):
		}
	}
	f := s.explain(err, "", NoDaemon)
	f.build = build
	return "", f
}

// answered reports a failure that only a host still connected could give.
func answered(err error) bool {
	var hello *helloError
	return errors.Is(err, remote.ErrNoDaemon) || errors.Is(err, remote.ErrNotFound) || errors.Is(err, remote.ErrTooOld) ||
		errors.As(err, &hello) && hello.reason == Version
}

func (s *server) explain(err error, otherwise, slow Reason) *failure {
	if errors.Is(err, context.DeadlineExceeded) {
		return &failure{reason: slow, text: fmt.Sprintf(slowFormat, s.host, quietLimit), own: true}
	}
	var hello *helloError
	if errors.As(err, &hello) {
		return &failure{reason: hello.reason, text: hello.text, own: true}
	}
	return describe(otherwise, err)
}

func (s *server) signIn(ctx context.Context, t *try) (*remote.Shared, error) {
	if !t.ask {
		ctx, cancel := context.WithTimeout(ctx, quietLimit)
		defer cancel()
		return remote.SignIn(ctx, s.host, s.files.Control, "", s)
	}
	asker, stop, err := remote.Listen(ctx, s.ask(t.member))
	if err != nil {
		return nil, err
	}
	defer stop()
	return remote.SignIn(ctx, s.host, s.files.Control, asker, s)
}

type helloError struct {
	reason Reason
	text   string
}

func (e *helloError) Error() string { return e.text }

// hello checks that a daemon answers and speaks this protocol. It gives the
// daemon's build, with an error too if the daemon sent it.
func (s *server) hello(ctx context.Context, shared *remote.Shared) (string, error) {
	ctx, cancel := context.WithTimeout(ctx, quietLimit)
	defer cancel()
	relay, err := shared.Relay(ctx)
	if err != nil {
		return "", err
	}
	defer relay.Close()
	only := make(chan net.Conn, 1)
	only <- relay
	conn, err := api.Dial(func(context.Context) (net.Conn, error) {
		select {
		case first := <-only:
			return first, nil
		default:
			return nil, net.ErrClosed
		}
	}, grpc.ConnectParams{Backoff: backoff.DefaultConfig, MinConnectTimeout: quietLimit})
	if err != nil {
		return "", err
	}
	defer conn.Close()
	var trailer metadata.MD
	reply, err := qroutonv1.NewWorkbenchServiceClient(conn).Hello(ctx, &qroutonv1.HelloRequest{
		Protocol: api.ProtocolVersion, Build: s.build, ClientName: clientName,
	}, grpc.Trailer(&trailer))
	switch {
	case err == nil:
		return reply.GetBuild(), nil
	case status.Code(err) == codes.FailedPrecondition:
		build := ""
		if sent := trailer.Get(api.BuildTrailer); len(sent) == 1 {
			build = sent[0]
		}
		return build, &helloError{reason: Version, text: api.FromStatus(err).Error()}
	default:
		return "", &helloError{reason: NoDaemon, text: fmt.Sprintf(silentFormat, s.host, api.FromStatus(err))}
	}
}
