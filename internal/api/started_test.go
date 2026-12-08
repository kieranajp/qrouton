package api

import (
	"encoding/json"
	"io"
	"maps"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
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
	hub := NewHub()
	kernel := core.New(core.Options{Root: root, Config: &config.Config{Root: root}}, NewRemote(hub), hub)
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
// listed page sees only its starts, and a caller with the token and no Origin
// sees only the starts made with none.
func TestEachOriginListsOnlyItsOwnStartsAndNoOriginListsOnlyNoOriginStarts(t *testing.T) {
	f, root := serveStarted(t)
	seedStarted(t, root, "from-listed", 0, startedBy(session.StartViaBrowser, listedOrigin))
	seedStarted(t, root, "from-other", 1, startedBy(session.StartViaBrowser, otherOrigin))
	seedStarted(t, root, "from-curl", 2, startedBy(session.StartViaBrowser, ""))
	for origin, want := range map[string][]string{
		listedOrigin: {"from-listed"},
		otherOrigin:  {"from-other"},
		"":           {"from-curl"},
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
	keys := []string{"branch", "commit", "createdAt", "name", "path", "pullRequest", "repo", "slug", "stage", "state", "tag", "unread"}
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
		if entry["tag"] != "" || entry["pullRequest"] != nil || entry["state"] != "unloaded" || entry["createdAt"] != "2026-12-08T16:00:00Z" {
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

// Catches a reply a cache may store, which could hide a state change from the
// next poll or answer a request carrying another token or another Origin.
func TestEveryReplyForbidsStorageAndVariesOnOrigin(t *testing.T) {
	f, root := serveStarted(t)
	seedStarted(t, root, "from-listed", 0, startedBy(session.StartViaBrowser, listedOrigin))
	seedStarted(t, root, "from-curl", 1, startedBy(session.StartViaBrowser, ""))
	statuses := map[int]bool{}
	for _, origin := range []string{"", listedOrigin, "https://evil.example"} {
		for _, tc := range []struct {
			name, method, path string
			token              bool
		}{
			{"list", http.MethodGet, browserListPath, true},
			{"get own", http.MethodGet, browserGetPrefix + "from-curl", true},
			{"get own", http.MethodGet, browserGetPrefix + "from-listed", true},
			{"get missing", http.MethodGet, browserGetPrefix + "no-such-session", true},
			{"no token", http.MethodGet, browserListPath, false},
			{"wrong method", http.MethodPost, browserListPath, true},
			{"preflight", http.MethodOptions, browserListPath, false},
			{"no route", http.MethodGet, "/elsewhere", true},
		} {
			r := send(t, f.read(t, tc.path, func(req *http.Request) {
				req.Method = tc.method
				if !tc.token {
					req.Header.Del("X-Qrouton-Token")
				}
				if origin != "" {
					req.Header.Set("Origin", origin)
				}
			}))
			statuses[r.status] = true
			for name, want := range map[string]string{"Cache-Control": "no-store", "Vary": "Origin"} {
				if got := r.header.Values(name); len(got) != 1 || got[0] != want {
					t.Fatalf("%s %s from %q answered %d with %s %v, want %q", tc.method, tc.path, origin, r.status, name, got, want)
				}
			}
		}
	}
	for _, want := range []int{http.StatusOK, http.StatusNoContent, http.StatusUnauthorized, http.StatusForbidden, http.StatusNotFound, http.StatusMethodNotAllowed} {
		if !statuses[want] {
			t.Fatalf("no case answered %d; answered %v", want, slices.Sorted(maps.Keys(statuses)))
		}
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
	tagged := &session.StartRecord{Via: session.StartViaBrowser, Origin: listedOrigin, Path: "internal/foo", Commit: "abc1234", Tag: buildingTag}
	seedStarted(t, root, "from-listed", 0, tagged)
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
		got.GetState() != "unloaded" || got.GetTag() != buildingTag || !got.GetCreatedAt().AsTime().Equal(time.Date(2026, 12, 8, 16, 0, 0, 0, time.UTC)) || got.GetPullRequest() != nil {
		t.Fatalf("GetStarted = %v", got)
	}
	listed := listedOrigin
	_, err = sessions.GetStarted(t.Context(), &qroutonv1.SessionServiceGetStartedRequest{Slug: started.GetSession(), Origin: &listed})
	refusedWith(t, err, codes.NotFound, "NOT_FOUND", core.ErrNotFound)
}

// Catches a no-Origin caller probing for another origin's session: its 404 must
// match a missing slug's in status, headers and bytes.
func TestANoOriginGetOfAnOtherOriginsSessionAnswersTheMissingSessions404(t *testing.T) {
	f, root := serveStarted(t)
	seedStarted(t, root, "from-listed", 0, startedBy(session.StartViaBrowser, listedOrigin))
	hidden := send(t, f.read(t, browserGetPrefix+"from-listed", nil))
	hidden.refused(t, http.StatusNotFound, "NOT_FOUND")
	if err := os.RemoveAll(filepath.Join(root, "from-listed")); err != nil {
		t.Fatal(err)
	}
	missing := send(t, f.read(t, browserGetPrefix+"from-listed", nil))
	hidden.header.Del("Date")
	missing.header.Del("Date")
	if missing.status != hidden.status || missing.raw != hidden.raw || !maps.EqualFunc(missing.header, hidden.header, slices.Equal) {
		t.Fatalf("hidden answered %d %v %q, missing %d %v %q", hidden.status, hidden.header, hidden.raw, missing.status, missing.header, missing.raw)
	}
}

const buildingTag = "web-python:http:public:GET /v1/foods/{id}"

// startBody is a valid start body carrying the given JSON for tag, or none when
// tag is empty.
func startBody(tag string) string {
	body := `{"repo":"acme/api","path":"internal/foo","commit":"abc1234","prompt":"Tidy this package"`
	if tag != "" {
		body += `,"tag":` + tag
	}
	return body + "}"
}

func withBody(body string, origin string) func(*http.Request) {
	return func(req *http.Request) {
		req.Body, req.ContentLength = io.NopCloser(strings.NewReader(body)), int64(len(body))
		if origin != "" {
			req.Header.Set("Origin", origin)
		}
	}
}

// Catches the tag dropped or altered anywhere from the start body to the list
// and the get, and an untagged start not coming back as "".
func TestATagRoundTripsThroughHTTPStartListAndGet(t *testing.T) {
	_, root, kernel := serveStartsOver(t, installed, nil)
	f := serveBrowserOver(t, &fakeStarter{}, kernel.Assembly)
	tagJSON, err := json.Marshal(buildingTag)
	if err != nil {
		t.Fatal(err)
	}
	tagged := send(t, f.request(t, withBody(startBody(string(tagJSON)), "")))
	untagged := send(t, f.request(t, withBody(startBody(""), "")))
	empty := send(t, f.request(t, withBody(startBody(`""`), "")))
	for _, r := range []reply{tagged, untagged, empty} {
		if r.status != http.StatusCreated {
			t.Fatalf("start = %d: %s", r.status, r.raw)
		}
	}
	if m, err := session.Load(filepath.Join(root, tagged.body["session"].(string))); err != nil || m.Start == nil || m.Start.Tag != buildingTag {
		t.Fatalf("the manifest records %+v, %v", m.Start, err)
	}
	want := map[string]string{tagged.body["session"].(string): buildingTag, untagged.body["session"].(string): "", empty.body["session"].(string): ""}
	list := send(t, f.read(t, browserListPath, nil))
	entries, _ := list.body["sessions"].([]any)
	if len(entries) != len(want) {
		t.Fatalf("the list = %s", list.raw)
	}
	for _, e := range entries {
		entry := e.(map[string]any)
		tag, present := entry["tag"]
		if !present || tag != want[entry["slug"].(string)] {
			t.Fatalf("listed %v with tag %v, want %q", entry["slug"], tag, want[entry["slug"].(string)])
		}
	}
	for slug, tag := range want {
		one := send(t, f.read(t, browserGetPrefix+slug, nil))
		if got, present := one.body["tag"]; !present || got != tag {
			t.Fatalf("GET %s tag = %v, want %q: %s", slug, got, tag, one.raw)
		}
	}
}

// Catches a no-Origin start landing in a page's list or the reverse, with real
// starts rather than seeded manifests, and the page's own scope shifting.
func TestStartsFromAnOriginAndFromNoneAreScopedApartThroughTheEndpoint(t *testing.T) {
	_, _, kernel := serveStartsOver(t, installed, nil)
	f := serveBrowserOver(t, &fakeStarter{}, kernel.Assembly)
	next := f.cfg.Snapshot()
	next.BrowserStart.Origins = []string{listedOrigin, otherOrigin}
	f.cfg.Replace(next)
	page := send(t, f.request(t, withBody(startBody(`"page"`), listedOrigin)))
	curl := send(t, f.request(t, withBody(startBody(`"curl"`), "")))
	if page.status != http.StatusCreated || curl.status != http.StatusCreated {
		t.Fatalf("starts = %d, %d: %s %s", page.status, curl.status, page.raw, curl.raw)
	}
	pageSlug, curlSlug := page.body["session"].(string), curl.body["session"].(string)
	for origin, want := range map[string][]string{listedOrigin: {pageSlug}, otherOrigin: {}, "": {curlSlug}} {
		got := listedSlugs(t, send(t, f.read(t, browserListPath, func(req *http.Request) {
			if origin != "" {
				req.Header.Set("Origin", origin)
			}
		})))
		if !slices.Equal(got, want) {
			t.Fatalf("Origin %q lists %v, want %v", origin, got, want)
		}
	}
	send(t, f.read(t, browserGetPrefix+pageSlug, nil)).refused(t, http.StatusNotFound, "NOT_FOUND")
	if one := send(t, f.read(t, browserGetPrefix+pageSlug, func(req *http.Request) { req.Header.Set("Origin", listedOrigin) })); one.status != http.StatusOK || one.body["tag"] != "page" {
		t.Fatalf("the page fetching its own start = %d: %s", one.status, one.raw)
	}
}

// Catches a tag the core's rules refuse, or that is not a string, getting past
// the endpoint, or an invalid one not naming the field.
func TestAnInvalidTagIsA400NamingTag(t *testing.T) {
	f, _ := serveStarted(t)
	long, _ := json.Marshal(strings.Repeat("a", 513))
	for name, tag := range map[string]string{
		"513 bytes":                    string(long),
		"NUL":                          `"a\u0000b"`,
		"newline":                      `"a\nb"`,
		"DEL":                          `"a\u007fb"`,
		"C1 control":                   `"a\u0085b"`,
		"invalid UTF-8":                "\"a\xffb\"",
		"lone high surrogate":          `"a\ud800b"`,
		"lone low surrogate":           `"\udc00"`,
		"high surrogate then a letter": `"\ud800\u0041"`,
		"a number":                     `7`,
		"an object":                    `{}`,
	} {
		r := send(t, f.request(t, withBody(startBody(tag), "")))
		r.refused(t, http.StatusBadRequest, "INVALID_REQUEST")
		if msg := r.body["error"].(map[string]any)["message"].(string); !strings.Contains(msg, "tag") {
			t.Errorf("%s: the refusal does not name tag: %s", name, r.raw)
		}
	}
}

// Catches the endpoint cutting a tag at the limit, reading an absent one as
// something other than empty, or refusing a paired surrogate escape or a U+FFFD
// the caller meant.
func TestATagOf512BytesReachesTheCoreAndAnAbsentOrEmptyOneIsEmpty(t *testing.T) {
	start := &fakeStarter{got: make(chan core.StartRequest, 3)}
	f := serveBrowserHandler(t, start)
	limit, _ := json.Marshal(strings.Repeat("a", 512))
	for tag, want := range map[string]string{string(limit): strings.Repeat("a", 512), "": "", `""`: "", "null": "",
		`"\ud83d\ude00"`: "\U0001F600", `"\ufffd"`: "\uFFFD"} {
		if r := send(t, f.request(t, withBody(startBody(tag), ""))); r.status != http.StatusCreated {
			t.Fatalf("tag %.20s = %d: %s", tag, r.status, r.raw)
		}
		if got := <-start.got; got.Tag != want {
			t.Fatalf("tag %.20s reached the core as %q", tag, got.Tag)
		}
	}
}

// Catches the gRPC request's tag being dropped before the core, and an invalid
// one getting past it.
func TestAGRPCStartStoresItsTagAndRefusesAnInvalidOne(t *testing.T) {
	p, root := serveStarts(t, installed, nil)
	sessions := qroutonv1.NewSessionServiceClient(hello(t, p))
	req := validStartRequest(t)
	req.Tag = buildingTag
	started, err := sessions.Start(t.Context(), req)
	if err != nil {
		t.Fatal(err)
	}
	m, err := session.Load(filepath.Join(root, started.GetSession()))
	if err != nil || m.Start == nil || m.Start.Tag != buildingTag || m.Start.Via != session.StartViaAPI {
		t.Fatalf("a gRPC start records %+v, %v", m.Start, err)
	}
	req.Tag = "a\x00b"
	_, err = sessions.Start(t.Context(), req)
	refusedWith(t, err, codes.InvalidArgument, "INVALID_REQUEST", core.ErrInvalidStart)
}
