package api

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	grpcstatus "google.golang.org/grpc/status"
)

// attached is a client that said Hello with capabilities and holds a live
// event stream, handing on each call the core makes on it.
type attached struct {
	conn  grpc.ClientConnInterface
	calls chan *qroutonv1.CapabilityRequest
}

func attach(t *testing.T, p *InProcess, capabilities ...core.Capability) *attached {
	t.Helper()
	names := make([]string, len(capabilities))
	for i, capability := range capabilities {
		names[i] = string(capability)
	}
	resp, err := qroutonv1.NewWorkbenchServiceClient(p.Conn).Hello(context.Background(),
		&qroutonv1.HelloRequest{Protocol: ProtocolVersion, ClientName: "test", Capabilities: names})
	if err != nil {
		t.Fatal(err)
	}
	a := &attached{conn: Identified(p.Conn, resp.GetClientId()), calls: make(chan *qroutonv1.CapabilityRequest, 16)}
	a.subscribe(t)
	return a
}

func (a *attached) subscribe(t *testing.T) {
	t.Helper()
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	stream, err := qroutonv1.NewEventServiceClient(a.conn).Subscribe(ctx, &qroutonv1.SubscribeRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := stream.Header(); err != nil {
		t.Fatal(err)
	}
	go func() {
		for {
			resp, err := stream.Recv()
			if err != nil {
				return
			}
			if call := resp.GetEvent().GetCapabilityRequest(); call != nil {
				a.calls <- call
			}
		}
	}()
}

func (a *attached) next(t *testing.T) *qroutonv1.CapabilityRequest {
	t.Helper()
	select {
	case call := <-a.calls:
		return call
	case <-time.After(5 * time.Second):
		t.Fatal("no call reached the client")
		return nil
	}
}

func (a *attached) none(t *testing.T) {
	t.Helper()
	select {
	case call := <-a.calls:
		t.Fatalf("the client got a call it should not have: %v", call)
	case <-time.After(100 * time.Millisecond):
	}
}

func (a *attached) answer(t *testing.T, reply *qroutonv1.CapabilityServiceAnswerRequest) error {
	t.Helper()
	_, err := qroutonv1.NewCapabilityServiceClient(a.conn).Answer(context.Background(), reply)
	return err
}

func text(s string) *string { return &s }

// Catches a call that never reaches the client, a path lost on the way, or an
// answer whose failure, text or unavailability does not come back to the core.
func TestEachCapabilityCallRoundTripsThroughTheClient(t *testing.T) {
	p, _ := served(t)
	client := attach(t, p, core.Capabilities...)
	remote := p.remote
	acts := map[string]struct {
		call func(string) error
		path func(*qroutonv1.CapabilityRequest) []byte
	}{
		"reveal":    {remote.Reveal, func(r *qroutonv1.CapabilityRequest) []byte { return r.GetReveal().GetPath() }},
		"openText":  {remote.OpenText, func(r *qroutonv1.CapabilityRequest) []byte { return r.GetOpenText().GetPath() }},
		"copyImage": {remote.CopyImage, func(r *qroutonv1.CapabilityRequest) []byte { return r.GetCopyImage().GetPath() }},
		"copyFile":  {remote.CopyFile, func(r *qroutonv1.CapabilityRequest) []byte { return r.GetCopyFile().GetPath() }},
	}
	path := "/sessions/octopus/\xff-not-utf8"
	for name, act := range acts {
		for _, tc := range []struct {
			reply       *qroutonv1.CapabilityServiceAnswerRequest
			fails       bool
			unavailable bool
		}{
			{reply: &qroutonv1.CapabilityServiceAnswerRequest{}},
			{reply: &qroutonv1.CapabilityServiceAnswerRequest{Error: text("")}, fails: true},
			{reply: &qroutonv1.CapabilityServiceAnswerRequest{Error: text("xdg-open: no handler")}, fails: true},
			{reply: &qroutonv1.CapabilityServiceAnswerRequest{Error: text("no command"), Unavailable: true}, fails: true, unavailable: true},
		} {
			done := make(chan error, 1)
			go func() { done <- act.call(path) }()
			req := client.next(t)
			if got := string(act.path(req)); got != path || req.GetId() == 0 {
				t.Fatalf("%s reached the client as id %d, path %q", name, req.GetId(), got)
			}
			tc.reply.Id = req.GetId()
			if err := client.answer(t, tc.reply); err != nil {
				t.Fatal(err)
			}
			err := <-done
			if (err != nil) != tc.fails || errors.Is(err, core.ErrUnavailable) != tc.unavailable ||
				(tc.fails && err.Error() != tc.reply.GetError()) {
				t.Fatalf("%s answered %v came back as %v", name, tc.reply, err)
			}
		}
	}

	for _, want := range []bool{true, false} {
		done := make(chan bool, 1)
		go func() { done <- remote.Focused() }()
		req := client.next(t)
		if req.GetFocused() == nil {
			t.Fatalf("Focused reached the client as %v", req)
		}
		if err := client.answer(t, &qroutonv1.CapabilityServiceAnswerRequest{Id: req.GetId(), Focused: want}); err != nil {
			t.Fatal(err)
		}
		if got := <-done; got != want {
			t.Fatalf("Focused answered %v came back as %v", want, got)
		}
	}

	remote.Raise()
	remote.SessionShown("/sessions/octopus")
	remote.Chime("/sessions/kraken")
	if req := client.next(t); req.GetRaise() == nil || req.GetId() != 0 {
		t.Fatalf("Raise reached the client as %v", req)
	}
	if req := client.next(t); string(req.GetSessionShown().GetRoot()) != "/sessions/octopus" || req.GetId() != 0 {
		t.Fatalf("SessionShown reached the client as %v", req)
	}
	if req := client.next(t); string(req.GetChime().GetSessionRoot()) != "/sessions/kraken" || req.GetId() != 0 {
		t.Fatalf("Chime reached the client as %v", req)
	}
}

// Catches a call that waits on a client that cannot make it, and a picker
// offered when no client has one.
func TestACallNoClientAdvertisesFailsUnavailableAtOnce(t *testing.T) {
	p, _ := served(t)
	client := attach(t, p)
	remote := p.remote
	for name, call := range map[string]func(string) error{
		"reveal": remote.Reveal, "openText": remote.OpenText, "copyImage": remote.CopyImage, "copyFile": remote.CopyFile,
	} {
		if err := call("/x"); !errors.Is(err, core.ErrUnavailable) {
			t.Fatalf("%s with no client that can = %v, want ErrUnavailable", name, err)
		}
	}
	if err := remote.Reveal("/x"); err.Error() != core.ErrNoRevealCommand.Error() {
		t.Fatalf("reveal with no client that can = %q, want the core's refusal text", err)
	}
	started := time.Now()
	if remote.Focused() || time.Since(started) > focusedTimeout/2 {
		t.Fatal("Focused with no window waited or answered true")
	}
	remote.Raise()
	remote.Chime("/x")
	client.none(t)

	view, err := p.core.Profiles.View()
	if err != nil || view.CanChooseFolder {
		t.Fatalf("View with no picker anywhere = %v, %v, want no folder picker", view, err)
	}
	attach(t, p, core.CapabilityChooseDirectory)
	if view, err := p.core.Profiles.View(); err != nil || !view.CanChooseFolder {
		t.Fatalf("View once a client has a picker = %v, %v, want the folder picker", view, err)
	}
}

// Catches a chime that rings on one client and not the rest.
func TestAChimeReachesEveryAttachedClient(t *testing.T) {
	p, _ := served(t)
	first := attach(t, p, core.CapabilityChime)
	second := attach(t, p, core.CapabilityChime, core.CapabilityWindow)
	deaf := attach(t, p, core.CapabilityWindow)
	p.remote.Chime("/sessions/octopus")
	for _, client := range []*attached{first, second} {
		if req := client.next(t); string(req.GetChime().GetSessionRoot()) != "/sessions/octopus" {
			t.Fatalf("a client got %v, want the chime", req)
		}
	}
	deaf.none(t)
}

// Catches a call routed to an older client, or lost on a newer one that has no
// stream to take it, and a client without a stream offered as able.
func TestACallGoesToTheNewestAdvertisingClientWithAStream(t *testing.T) {
	p, _ := served(t)
	older := attach(t, p, core.CapabilityReveal)
	newer := attach(t, p, core.CapabilityReveal)
	go func() { _ = p.remote.Reveal("/x") }()
	req := newer.next(t)
	older.none(t)
	if err := newer.answer(t, &qroutonv1.CapabilityServiceAnswerRequest{Id: req.GetId()}); err != nil {
		t.Fatal(err)
	}

	resp, err := qroutonv1.NewWorkbenchServiceClient(p.Conn).Hello(context.Background(),
		&qroutonv1.HelloRequest{Protocol: ProtocolVersion, ClientName: "streamless", Capabilities: []string{string(core.CapabilityReveal)}})
	if err != nil || resp.GetClientId() == "" {
		t.Fatal(err)
	}
	go func() { _ = p.remote.Reveal("/y") }()
	req = newer.next(t)
	if err := newer.answer(t, &qroutonv1.CapabilityServiceAnswerRequest{Id: req.GetId()}); err != nil {
		t.Fatal(err)
	}

	if _, err := qroutonv1.NewWorkbenchServiceClient(p.Conn).Hello(context.Background(),
		&qroutonv1.HelloRequest{Protocol: ProtocolVersion, ClientName: "streamless", Capabilities: []string{string(core.CapabilityCopyFile)}}); err != nil {
		t.Fatal(err)
	}
	if p.remote.Supports(core.CapabilityCopyFile) {
		t.Fatal("a client with no stream counts as able to copy a file")
	}
	if err := p.remote.CopyFile("/z"); !errors.Is(err, core.ErrUnavailable) || err.Error() != ErrNoStream.Error() {
		t.Fatalf("a copy only a streamless client advertised = %v, want ErrNoStream", err)
	}
}

// Catches a client answering a call that went to another, and an answer that
// lands after the core stopped waiting.
func TestOnlyTheCalledClientAnswersAndOnlyWhileTheCoreWaits(t *testing.T) {
	p, _ := served(t)
	p.remote.answerTimeout = 200 * time.Millisecond
	called := attach(t, p, core.CapabilityReveal)
	other := attach(t, p)
	done := make(chan error, 1)
	go func() { done <- p.remote.Reveal("/x") }()
	req := called.next(t)
	refused := func(err error) bool {
		return grpcstatus.Code(err) == codes.NotFound && errors.Is(FromStatus(err), ErrNoCall)
	}
	if err := other.answer(t, &qroutonv1.CapabilityServiceAnswerRequest{Id: req.GetId()}); !refused(err) {
		t.Fatalf("another client's answer = %v, want NotFound NO_CALL", err)
	}
	if err := <-done; !errors.Is(err, ErrNoAnswer) {
		t.Fatalf("a call nobody answered = %v, want ErrNoAnswer", err)
	}
	if err := called.answer(t, &qroutonv1.CapabilityServiceAnswerRequest{Id: req.GetId()}); !refused(err) {
		t.Fatalf("an answer after the timeout = %v, want NotFound NO_CALL", err)
	}
}

// Catches a chime that rings while the user watches only because a silent
// client held Focused open past its bound.
func TestFocusedAnswersFalseAfterItsTimeout(t *testing.T) {
	p, _ := served(t)
	client := attach(t, p, core.CapabilityWindow)
	started := time.Now()
	if p.remote.Focused() {
		t.Fatal("Focused with a silent client answered true")
	}
	if waited := time.Since(started); waited < focusedTimeout || waited > focusedTimeout+2*time.Second {
		t.Fatalf("Focused with a silent client waited %v, want about %v", waited, focusedTimeout)
	}
	if req := client.next(t); req.GetFocused() == nil {
		t.Fatalf("the client got %v, want Focused", req)
	}
}

// Catches Close waiting out a handler whose call sits on a client that never
// answers: the server waits for every handler.
func TestCloseEndsACallWaitingOnItsClient(t *testing.T) {
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Remove(socket) })
	root := t.TempDir()
	if err := os.MkdirAll(filepath.Join(root, "octopus"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := session.WriteManifest(filepath.Join(root, "octopus"), session.Manifest{Slug: "octopus", Mode: session.ModeAssistant}); err != nil {
		t.Fatal(err)
	}
	p, err := Start(core.Options{Root: root, Config: &config.Config{Root: root}}, socket, "test-build")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(p.Close)
	client := attach(t, p, core.CapabilityReveal)
	done := make(chan error, 1)
	go func() {
		_, err := qroutonv1.NewSessionServiceClient(client.conn).Reveal(context.Background(), &qroutonv1.SessionServiceRevealRequest{Slug: "octopus"})
		done <- err
	}()
	client.next(t)
	closed := make(chan struct{})
	go func() {
		p.Close()
		close(closed)
	}()
	select {
	case <-closed:
	case <-time.After(5 * time.Second):
		t.Fatal("Close waited on a call its client never answered")
	}
	if err := <-done; err == nil {
		t.Fatal("a reveal cut off by Close succeeded")
	}
	if err := p.remote.Reveal("/x"); !errors.Is(err, core.ErrShuttingDown) {
		t.Fatalf("a call after Close = %v, want ErrShuttingDown", err)
	}
}
