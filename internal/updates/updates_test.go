package updates

import (
	"context"
	"fmt"
	"net/http"
	"net/http/httptest"
	"testing"
)

// Catches 1.10 sorting before 1.9, and an odd tag offered as an update.
func TestNewerComparesVersions(t *testing.T) {
	cases := []struct {
		name            string
		latest, current string
		want            bool
	}{
		{"equal", "1.2.3", "1.2.3", false},
		{"patch bump", "1.2.4", "1.2.3", true},
		{"minor bump", "1.3.0", "1.2.9", true},
		{"major bump", "2.0.0", "1.9.9", true},
		{"numeric, not alphabetic", "1.10.0", "1.9.0", true},
		{"v prefix", "v1.2.3", "1.2.2", true},
		{"two-part tag", "1.5", "1.4.0", true},
		{"older latest", "1.0.0", "2.0.0", false},
		{"non-numeric tag", "not-a-version", "1.0.0", false},
		{"empty current", "1.0.0", "", true},
	}
	for _, c := range cases {
		t.Run(c.name, func(t *testing.T) {
			if got := newer(c.latest, c.current); got != c.want {
				t.Fatalf("newer(%q, %q) = %v, want %v", c.latest, c.current, got, c.want)
			}
		})
	}
}

// Catches a release with nowhere to open.
func TestNewerAnswersTheReleaseItsPageAndWhoAsked(t *testing.T) {
	for _, c := range []struct{ name, body, url string }{
		{"page named", `{"tag_name":"v1.4.0","html_url":"https://example.com/v1.4.0"}`, "https://example.com/v1.4.0"},
		{"page missing", `{"tag_name":"v1.4.0"}`, fallbackURL},
	} {
		t.Run(c.name, func(t *testing.T) {
			var agent string
			server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				agent = r.UserAgent()
				fmt.Fprint(w, c.body)
			}))
			defer server.Close()
			release, found, err := Newer(context.Background(), server.Client(), server.URL, "1.0.0")
			if err != nil || !found || release.Version != "1.4.0" || release.URL != c.url {
				t.Fatalf("release = %+v, %v, %v", release, found, err)
			}
			if agent != "qrouton/1.0.0" {
				t.Fatalf("user agent = %q", agent)
			}
		})
	}
}

// Catches a brew command offered on Linux.
func TestOnlyMacOSHasAnUpgradeCommand(t *testing.T) {
	if got := command("darwin"); got != "brew upgrade --cask qrouton" {
		t.Fatalf("macOS command = %q", got)
	}
	if got := command("linux"); got != "" {
		t.Fatalf("Linux command = %q, want none", got)
	}
}

// A reply that names no version must not be taken for "nothing newer".
func TestAnAnswerWithoutAVersionIsAnError(t *testing.T) {
	for _, body := range []string{`{}`, `{"tag_name":"nightly"}`, `{not json`} {
		server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) { fmt.Fprint(w, body) }))
		if _, found, err := Newer(context.Background(), server.Client(), server.URL, "1.0.0"); err == nil || found {
			t.Errorf("%s: found = %v, err = %v", body, found, err)
		}
		server.Close()
	}
}
