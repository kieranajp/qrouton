package api

import (
	"errors"
	"fmt"
	"testing"

	"github.com/kieranajp/qrouton/internal/core"
	"google.golang.org/genproto/googleapis/rpc/errdetails"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

// Catches a sentinel that loses its identity or its text crossing the wire,
// which would change what a caller checks for or what the window shows.
func TestEverySentinelInTheTableKeepsItsIdentityAndTextAcrossTheWire(t *testing.T) {
	for _, row := range wireErrors {
		sent := fmt.Errorf("while answering: %w", row.sentinel)
		back := FromStatus(ToStatus(sent))
		if back.Error() != sent.Error() {
			t.Fatalf("%q came back as %q", sent, back)
		}
		if !errors.Is(back, row.sentinel) {
			t.Fatalf("%q no longer matches its sentinel", back)
		}
		for _, other := range wireErrors {
			if errors.Is(back, other.sentinel) != errors.Is(sent, other.sentinel) {
				t.Fatalf("%q came back with a different answer to matching %v", back, other.sentinel)
			}
		}
	}
	if back := FromStatus(ToStatus(errors.New("plain failure"))); back.Error() != "plain failure" {
		t.Fatalf("a plain failure came back as %q", back)
	}
	if FromStatus(ToStatus(nil)) != nil {
		t.Fatal("no error came back as one")
	}
}

// Catches identity read from the message: a refusal whose text was reworded
// must still match its sentinel and still read as it was sent.
func TestARewordedRefusalStillMatchesItsSentinel(t *testing.T) {
	for _, tc := range []struct {
		sentinel error
		reason   string
	}{
		{core.ErrNoConversation, "NO_CONVERSATION"},
		{ErrNoSubscriber, "NO_SUBSCRIBER"},
	} {
		s, err := status.New(codes.FailedPrecondition, "said another way").
			WithDetails(&errdetails.ErrorInfo{Reason: tc.reason, Domain: errorDomain})
		if err != nil {
			t.Fatal(err)
		}
		back := FromStatus(s.Err())
		if !errors.Is(back, tc.sentinel) || back.Error() != "said another way" {
			t.Fatalf("a reworded %v came back as %q, matching %v", tc.sentinel, back, errors.Is(back, tc.sentinel))
		}
	}
	reworded, _ := status.New(codes.FailedPrecondition, "said another way").
		WithDetails(&errdetails.ErrorInfo{Reason: "NO_SUBSCRIBER", Domain: errorDomain})
	if !errors.Is(FromStatus(reworded.Err()), ErrNoSubscriber) {
		t.Fatal("a reworded attach with no subscriber read as some other failure")
	}
}

// Catches a sentinel that claims every error sharing its code, such as a
// switch with no conversation reading as an attach with no subscriber.
func TestAnErrorSharingASentinelsCodeMatchesOnlyItsOwnSentinel(t *testing.T) {
	if errors.Is(FromStatus(ToStatus(core.ErrNoConversation)), ErrNoSubscriber) {
		t.Fatal("a switch with no conversation read as an attach with no subscriber")
	}
	if errors.Is(FromStatus(status.Error(codes.FailedPrecondition, ErrNoSubscriber.Error())), ErrNoSubscriber) {
		t.Fatal("an error with the no-subscriber text and no reason read as one")
	}
	if back := FromStatus(ToStatus(ErrNoSubscriber)); errors.Is(back, core.ErrNoConversation) || errors.Is(back, core.ErrProfileUnswitchable) {
		t.Fatalf("%q came back matching a switch refusal", back)
	}
}

// Catches a joined error that keeps only one of its identities, such as a
// switch that found no conversation and could not drain the old agent.
func TestAJoinedRefusalKeepsEveryIdentity(t *testing.T) {
	sent := errors.Join(core.ErrNoConversation, fmt.Errorf("booting it again: %w", core.ErrGroupNotDrained))
	back := FromStatus(ToStatus(sent))
	if back.Error() != sent.Error() {
		t.Fatalf("%q came back as %q", sent, back)
	}
	for _, sentinel := range []error{core.ErrNoConversation, core.ErrGroupNotDrained} {
		if !errors.Is(back, sentinel) {
			t.Fatalf("%q lost %v", back, sentinel)
		}
	}
}
