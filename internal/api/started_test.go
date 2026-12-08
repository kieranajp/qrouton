package api

import (
	"maps"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/session"
	"google.golang.org/grpc/codes"
)

const otherOrigin = "http://127.0.0.1:5173"

// serveStarted serves the endpoint over a real core with an empty sessions
// root, listing otherOrigin beside listedOrigin.
func serveStarted(t *testing.T) (*browserFixture, string) {
	t.Helper()
	root := t.TempDir()
	kernel := core.New(core.Options{Root: root, Config: &config.Config{Root: root}}, &fakeClient{}, NewHub())
	t.Cleanup(kernel.Shutdown)
	f := serveBrowserOver(t, &fakeStarter{}, kernel.Assembly)
	next := f.cfg.Snapshot()
	next.BrowserStart.Origins = []string{listedOrigin, otherOrigin}
	f.cfg.Replace(next)
	return f, root
}

func startedBy(via session.StartVia, origin string) *session.StartRecord {
	return &session.StartRecord{Via: via, Origin: origin, Path: "internal/foo", Commit: "abc1234"}
}

// seedStarted writes a session minutes after a fixed time, tagged with record.
func seedStarted(t *testing.T, root, slug string, minutes int, record *session.StartRecord) {
	t.Helper()
	dir := filepath.Join(root, slug)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	created := time.Date(2026, 12, 8, 16, 0, 0, 0, time.UTC).Add(time.Duration(minutes) * time.Minute)
	if err := session.WriteManifest(dir, session.Manifest{Name: slug, Slug: slug, CreatedAt: created, Start: record}); err != nil {
		t.Fatal(err)
	}
}

func listedSlugs(t *testing.T, r reply) []string {
	t.Helper()
	sessions, ok := r.body["sessions"].([]any)
	if r.status != http.StatusOK || len(r.body) != 1 || !ok {
		t.Fatalf("list = %d: %s", r.status, r.raw)
	}
	slugs := []string{}
	for _, s := range sessions {
		slugs = append(slugs, s.(map[string]any)["slug"].(string))
	}
	return slugs
}

// Catches the endpoint scoping by anything but the caller's own Origin: each
// listed page sees only its starts, and curl with the token sees every one.
func TestEachOriginListsOnlyItsOwnStartsAndNoOriginListsThemAll(t *testing.T) {
	f, root := serveStarted(t)
	seedStarted(t, root, "from-listed", 0, startedBy(session.StartViaBrowser, listedOrigin))
	seedStarted(t, root, "from-other", 1, startedBy(session.StartViaBrowser, otherOrigin))
	seedStarted(t, root, "from-curl", 2, startedBy(session.StartViaBrowser, ""))
	for origin, want := range map[string][]string{
		listedOrigin: {"from-listed"},
		otherOrigin:  {"from-other"},
		"":           {"from-curl", "from-other", "from-listed"},
	} {
		r := send(t, f.read(t, browserListPath, func(req *http.Request) {
			if origin != "" {
				req.Header.Set("Origin", origin)
			}
		}))
		if got := listedSlugs(t, r); !slices.Equal(got, want) {
			t.Fatalf("Origin %q lists %v, want %v", origin, got, want)
		}
	}
}

// Catches a key renamed or dropped on its way to the game, or a list sent as
// a bare array.
func TestAStartedSessionCarriesExactlyTheSpecsKeys(t *testing.T) {
	f, root := serveStarted(t)
	seedStarted(t, root, "cleanup-foo-1a2b", 0, startedBy(session.StartViaBrowser, ""))
	keys := []string{"branch", "commit", "createdAt", "name", "path", "pullRequest", "repo", "slug", "stage", "state", "unread"}
	list := send(t, f.read(t, browserListPath, nil))
	if got := listedSlugs(t, list); len(got) != 1 {
		t.Fatalf("the list holds %v", got)
	}
	one := send(t, f.read(t, browserGetPrefix+"cleanup-foo-1a2b", nil))
	if one.status != http.StatusOK {
		t.Fatalf("GET one = %d: %s", one.status, one.raw)
	}
	for name, entry := range map[string]map[string]any{"listed": list.body["sessions"].([]any)[0].(map[string]any), "fetched": one.body} {
		if got := slices.Sorted(maps.Keys(entry)); !slices.Equal(got, keys) {
			t.Fatalf("the %s session's keys are %v, want %v", name, got, keys)
		}
		if entry["pullRequest"] != nil || entry["state"] != "unloaded" || entry["createdAt"] != "2026-12-08T16:00:00Z" {
			t.Fatalf("the %s session = %v", name, entry)
		}
	}
}

// Catches a slug probe telling a hidden session from a missing one, and the
// window's or the API's sessions being fetchable from the browser.
func TestAHiddenAndAMissingSessionAnswerTheSame404(t *testing.T) {
	f, root := serveStarted(t)
	seedStarted(t, root, "from-listed", 0, startedBy(session.StartViaBrowser, listedOrigin))
	seedStarted(t, root, "from-window", 1, nil)
	seedStarted(t, root, "from-api", 2, startedBy(session.StartViaAPI, ""))
	fromOther := func(req *http.Request) { req.Header.Set("Origin", otherOrigin) }
	hidden := send(t, f.read(t, browserGetPrefix+"from-listed", fromOther))
	hidden.refused(t, http.StatusNotFound, "NOT_FOUND")
	if err := os.RemoveAll(filepath.Join(root, "from-listed")); err != nil {
		t.Fatal(err)
	}
	missing := send(t, f.read(t, browserGetPrefix+"from-listed", fromOther))
	hidden.header.Del("Date")
	missing.header.Del("Date")
	if missing.status != hidden.status || missing.raw != hidden.raw || !maps.EqualFunc(missing.header, hidden.header, slices.Equal) {
		t.Fatalf("hidden answered %d %v %q, missing %d %v %q", hidden.status, hidden.header, hidden.raw, missing.status, missing.header, missing.raw)
	}
	for _, slug := range []string{"from-window", "from-api"} {
		send(t, f.read(t, browserGetPrefix+slug, nil)).refused(t, http.StatusNotFound, "NOT_FOUND")
	}
}

// Catches a read routed before the token, which would hand any page that passes
// the Origin check, or none at all, the session list.
func TestAReadWithoutTheTokenIsUnauthenticated(t *testing.T) {
	f := serveBrowserHandler(t, &fakeStarter{})
	for _, path := range []string{browserListPath, browserGetPrefix + "cleanup-foo-4f3a"} {
		for _, origin := range []string{"", listedOrigin} {
			send(t, f.read(t, path, func(req *http.Request) {
				req.Header.Del("X-Qrouton-Token")
				if origin != "" {
					req.Header.Set("Origin", origin)
				}
			})).refused(t, http.StatusUnauthorized, "UNAUTHENTICATED")
		}
	}
	if f.start.reads.Load() != 0 {
		t.Fatal("a read without the token reached the core")
	}
}

// Catches one route's methods answering for another: a POST to the list, or a
// GET of the start, must be refused with the route's own Allow.
func TestEachRouteRefusesAnotherMethodWithItsOwnAllow(t *testing.T) {
	f := serveBrowserHandler(t, &fakeStarter{})
	for _, tc := range []struct {
		method, path, allow string
	}{
		{http.MethodPost, browserListPath, "GET, OPTIONS"},
		{http.MethodDelete, browserGetPrefix + "cleanup-foo-4f3a", "GET, OPTIONS"},
		{http.MethodGet, browserStartPath, "POST, OPTIONS"},
	} {
		r := send(t, f.request(t, func(req *http.Request) {
			req.Method, req.URL.Path = tc.method, tc.path
			if tc.method != http.MethodPost {
				req.Body = http.NoBody
			}
		}))
		r.refused(t, http.StatusMethodNotAllowed, "METHOD_NOT_ALLOWED")
		if got := r.header.Values("Allow"); len(got) != 1 || got[0] != tc.allow {
			t.Fatalf("%s %s: Allow = %v, want %q", tc.method, tc.path, got, tc.allow)
		}
	}
	if f.start.calls.Load() != 0 || f.start.reads.Load() != 0 {
		t.Fatal("a refused method reached the core")
	}
}

// Catches the RPCs scoping an unset origin as the zero scope, or a gRPC start
// tagged as the browser's.
func TestTheStartedRPCsScopeByOptionalOriginAndNeverListAPIStarts(t *testing.T) {
	p, root := serveStarts(t, installed, nil)
	sessions := qroutonv1.NewSessionServiceClient(hello(t, p))
	started, err := sessions.Start(t.Context(), validStartRequest(t))
	if err != nil {
		t.Fatal(err)
	}
	m, err := session.Load(filepath.Join(root, started.GetSession()))
	if err != nil {
		t.Fatal(err)
	}
	if want := (session.StartRecord{Via: session.StartViaAPI, Path: "internal/foo", Commit: "abc1234"}); m.Start == nil || *m.Start != want {
		t.Fatalf("a gRPC start records %+v, want %+v", m.Start, want)
	}
	seedStarted(t, root, "from-listed", 0, startedBy(session.StartViaBrowser, listedOrigin))
	seedStarted(t, root, "from-curl", 1, startedBy(session.StartViaBrowser, ""))

	all, err := sessions.ListStarted(t.Context(), &qroutonv1.SessionServiceListStartedRequest{})
	if err != nil {
		t.Fatal(err)
	}
	var slugs []string
	for _, s := range all.GetSessions() {
		slugs = append(slugs, s.GetSlug())
	}
	if !slices.Equal(slugs, []string{"from-curl", "from-listed"}) {
		t.Fatalf("an unscoped list = %v", slugs)
	}
	curl := ""
	scoped, err := sessions.ListStarted(t.Context(), &qroutonv1.SessionServiceListStartedRequest{Origin: &curl})
	if err != nil || len(scoped.GetSessions()) != 1 || scoped.GetSessions()[0].GetSlug() != "from-curl" {
		t.Fatalf("a list scoped to no origin = %v, %v", scoped, err)
	}
	one, err := sessions.GetStarted(t.Context(), &qroutonv1.SessionServiceGetStartedRequest{Slug: "from-listed"})
	if err != nil {
		t.Fatal(err)
	}
	got := one.GetSession()
	if got.GetSlug() != "from-listed" || got.GetName() != "from-listed" || got.GetPath() != "internal/foo" || got.GetCommit() != "abc1234" ||
		got.GetState() != "unloaded" || !got.GetCreatedAt().AsTime().Equal(time.Date(2026, 12, 8, 16, 0, 0, 0, time.UTC)) || got.GetPullRequest() != nil {
		t.Fatalf("GetStarted = %v", got)
	}
	listed := listedOrigin
	_, err = sessions.GetStarted(t.Context(), &qroutonv1.SessionServiceGetStartedRequest{Slug: started.GetSession(), Origin: &listed})
	refusedWith(t, err, codes.NotFound, "NOT_FOUND", core.ErrNotFound)
}
