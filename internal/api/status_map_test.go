package api

import (
	"testing"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/status"
)

// Catches a mapper that drops the icon or half of it, for a stored icon or a
// hashed one.
func TestASessionRowSendsItsIcon(t *testing.T) {
	for _, m := range []session.Manifest{
		{Slug: "stored", Icon: session.Icon{Object: "top_hat", Ink: "teal"}},
		{Slug: "older"},
	} {
		icon := m.ResolvedIcon()
		got := sessionRow(status.SessionRow{Icon: icon}).GetIcon()
		if got.GetObject() != icon.Object || got.GetInk() != icon.Ink {
			t.Errorf("%s sent %v, want %+v", m.Slug, got, icon)
		}
		if got.GetObject() == qroutonv1.SessionObject_SESSION_OBJECT_UNSPECIFIED || got.GetInk() == qroutonv1.SessionInk_SESSION_INK_UNSPECIFIED {
			t.Errorf("%s sent an unspecified icon: %v", m.Slug, got)
		}
	}
}
