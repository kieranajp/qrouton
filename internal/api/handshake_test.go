package api

import (
	"context"
	"fmt"
	"os"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"
)

// Catches a core that serves a client speaking another protocol, or one whose
// refusal leaves the user unable to tell which side is out of date.
func TestHelloRefusesAnotherProtocolAndNamesBoth(t *testing.T) {
	p := serve(t, newFakeOllama())
	var trailer metadata.MD
	_, err := qroutonv1.NewWorkbenchServiceClient(p.Conn).Hello(context.Background(), &qroutonv1.HelloRequest{Protocol: 1}, grpc.Trailer(&trailer))
	if status.Code(err) != codes.FailedPrecondition {
		t.Fatalf("Hello with another protocol = %v, want FailedPrecondition", err)
	}
	if build := trailer.Get(BuildTrailer); len(build) != 1 || build[0] != "test-build" {
		t.Fatalf("the refusal names the build %q", build)
	}
	for _, n := range []string{"1", "2"} {
		if !strings.Contains(status.Convert(err).Message(), n) {
			t.Fatalf("refusal %q does not name protocol %s", status.Convert(err).Message(), n)
		}
	}
}

// Catches a build mismatch refused like a protocol one, which would stop a
// rebuilt desktop from reaching the core it has to offer to restart.
func TestHelloAcceptsAnotherBuildAndReportsItsOwn(t *testing.T) {
	p := serve(t, newFakeOllama())
	resp, err := qroutonv1.NewWorkbenchServiceClient(p.Conn).Hello(context.Background(), &qroutonv1.HelloRequest{Protocol: ProtocolVersion, Build: "other"})
	if err != nil || resp.GetBuild() != "test-build" || resp.GetProtocol() != ProtocolVersion || resp.GetClientId() == "" {
		t.Fatalf("Hello = %+v, %v", resp, err)
	}
}

// Catches an interceptor that lets an unidentified client past, or one that
// accepts an id Hello never issued. Unauthenticated keeps it apart from an
// attach with no live stream, which is FailedPrecondition.
func TestACallBeforeHelloFailsUnauthenticated(t *testing.T) {
	p := serve(t, newFakeOllama())
	for name, conn := range map[string]grpc.ClientConnInterface{"no id": p.Conn, "unknown id": Identified(p.Conn, "forged")} {
		_, err := qroutonv1.NewOllamaServiceClient(conn).Check(context.Background(), &qroutonv1.CheckRequest{})
		if status.Code(err) != codes.Unauthenticated {
			t.Fatalf("%s: Check = %v, want Unauthenticated", name, err)
		}
		stream, err := qroutonv1.NewEventServiceClient(conn).Subscribe(t.Context(), &qroutonv1.SubscribeRequest{})
		if err == nil {
			_, err = stream.Recv()
		}
		if status.Code(err) != codes.Unauthenticated {
			t.Fatalf("%s: Subscribe = %v, want Unauthenticated", name, err)
		}
	}
	if _, err := qroutonv1.NewOllamaServiceClient(hello(t, p)).Check(context.Background(), &qroutonv1.CheckRequest{}); err != nil {
		t.Fatalf("Check after Hello = %v", err)
	}
}

// Catches a window that calls as the user stops the daemon being told to say
// Hello again, after which it starts the daemon the user has just stopped.
func TestACallToAStoppedDaemonSaysItWasStopped(t *testing.T) {
	p := serve(t, newFakeOllama())
	client := qroutonv1.NewOllamaServiceClient(hello(t, p))
	p.remote.close(ErrWorkbenchStopped)
	_, err := client.Check(t.Context(), &qroutonv1.CheckRequest{})
	refusedWith(t, err, codes.Unavailable, "WORKBENCH_STOPPED", ErrWorkbenchStopped)
}

func TestHelloScopesCursorsToOneServerLifetime(t *testing.T) {
	hello := func(p *InProcess) *qroutonv1.HelloResponse {
		t.Helper()
		resp, err := qroutonv1.NewWorkbenchServiceClient(p.Conn).Hello(t.Context(), &qroutonv1.HelloRequest{Protocol: ProtocolVersion})
		if err != nil || resp.GetInstanceId() == "" || time.Duration(resp.GetGraceSeconds())*time.Second != clientGrace {
			t.Fatalf("Hello = %v, %v", resp, err)
		}
		return resp
	}
	p, _ := served(t)
	a, b := hello(p), hello(p)
	if a.GetInstanceId() != b.GetInstanceId() || a.GetClientId() == b.GetClientId() {
		t.Fatalf("unexpected identities: %v, %v", a, b)
	}
	other, _ := served(t)
	if hello(other).GetInstanceId() == a.GetInstanceId() {
		t.Fatal("two servers shared an instance id")
	}
}

func TestClientGraceFollowsOnlyTheCurrentSubscription(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		h := NewHub()
		unused := h.add(client{})
		id := h.add(client{})
		first, _, _, _ := h.subscribe(id, 0)
		second, _, _, _ := h.subscribe(id, 0)
		<-first.done
		if first.reason != ErrStreamReplaced {
			t.Fatalf("old stream ended with %v", first.reason)
		}
		h.unsubscribe(first)
		advance := func(d time.Duration) { time.Sleep(d); synctest.Wait() }
		advance(clientGrace)
		if stale, _, _, _ := h.subscribe(unused, 0); stale != nil {
			t.Fatal("an unused id never expired")
		}
		if h.streamFor(id) != second {
			t.Fatal("old stream cleanup dropped the replacement")
		}
		h.unsubscribe(second)
		advance(clientGrace / 2)
		resumed, _, _, _ := h.subscribe(id, 0)
		if resumed == nil {
			t.Fatal("a client could not reconnect during grace")
		}
		advance(clientGrace)
		if h.streamFor(id) != resumed {
			t.Fatal("expiry dropped a live subscription")
		}
		h.unsubscribe(resumed)
		advance(clientGrace)
		if expired, _, _, _ := h.subscribe(id, 0); expired != nil {
			t.Fatal("a disconnected client survived grace")
		}
	})
}

// Catches the window renamed on one side only, after which the daemon stops asking
// it for a summary. No generated code is shared by the two languages.
func TestTheWindowCallsItselfWhatTheDaemonExpects(t *testing.T) {
	source, err := os.ReadFile("../../desktop/src/session.rs")
	if err != nil {
		t.Fatal(err)
	}
	if want := fmt.Sprintf("name: %q,", WindowClient); !strings.Contains(string(source), want) {
		t.Fatalf("the window's handshake has no %s", want)
	}
}
