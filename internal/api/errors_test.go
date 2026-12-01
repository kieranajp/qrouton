package api

import (
	"errors"
	"fmt"
	"testing"

	"github.com/kieranajp/qrouton/internal/core"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

// Catches a refusal that loses its text or its sentinel crossing the wire, which
// would change what the page shows or what a caller checks for.
func TestACoreErrorKeepsItsTextAndSentinelAcrossTheWire(t *testing.T) {
	for _, tc := range []struct {
		err      error
		sentinel error
	}{
		{core.ErrNoRevealCommand, core.ErrUnavailable},
		{core.UnknownSession("ghost"), core.ErrNotFound},
		{core.ErrNoSuchAsset, core.ErrNotFound},
		{errors.Join(core.ErrNoConversation, errors.New("the old agent could not boot again")), core.ErrNoConversation},
		{fmt.Errorf("%w: %q", core.ErrProfileUnswitchable, "codex"), core.ErrProfileUnswitchable},
		{errors.Join(core.ErrGroupNotDrained, errors.New("replaced")), core.ErrGroupNotDrained},
		{errors.New("plain failure"), nil},
	} {
		back := FromStatus(toStatus(tc.err))
		if back.Error() != tc.err.Error() {
			t.Fatalf("%q came back as %q", tc.err, back)
		}
		if tc.sentinel != nil && !errors.Is(back, tc.sentinel) {
			t.Fatalf("%q no longer matches %v", back, tc.sentinel)
		}
	}
	if FromStatus(toStatus(nil)) != nil {
		t.Fatal("no error came back as one")
	}
}

// Catches a sentinel that claims every error sharing its code, such as an
// attach with no subscriber coming back as a switch with no conversation.
func TestAnErrorSharingASentinelsCodeButNotItsTextMatchesNoSentinel(t *testing.T) {
	back := FromStatus(status.Error(codes.FailedPrecondition, ErrNoSubscriber.Error()))
	for _, sentinel := range []error{core.ErrNoConversation, core.ErrProfileUnswitchable} {
		if errors.Is(back, sentinel) {
			t.Fatalf("%q came back matching %v", back, sentinel)
		}
	}
	if back.Error() != ErrNoSubscriber.Error() {
		t.Fatalf("%q came back as %q", ErrNoSubscriber, back)
	}
	if NoSubscriber(toStatus(core.ErrNoConversation)) {
		t.Fatal("a switch with no conversation read as an attach with no subscriber")
	}
}
