package api

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
	"go.uber.org/goleak"
)

const testToken = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

const listedOrigin = "http://localhost:5173"

// fakeStarter records each start and answers with err, or a session. It lists
// nothing and counts each read.
type fakeStarter struct {
	calls atomic.Int32
	reads atomic.Int32
	err   error
	got   chan core.StartRequest
}

func (f *fakeStarter) ListStarted(core.StartedScope) ([]core.StartedSession, error) {
	f.reads.Add(1)
	return []core.StartedSession{}, nil
}

func (f *fakeStarter) GetStarted(slug string, _ core.StartedScope) (core.StartedSession, error) {
	f.reads.Add(1)
	return core.StartedSession{}, core.UnknownSession(slug)
}

func (f *fakeStarter) Start(_ context.Context, req core.StartRequest) (core.StartResult, error) {
	f.calls.Add(1)
	if f.got != nil {
		f.got <- req
	}
	if f.err != nil {
		return core.StartResult{}, f.err
	}
	return core.StartResult{Slug: "cleanup-foo-4f3a", Name: "foo (api)", Branch: "chore/cleanup-foo-4f3a"}, nil
}

// browserFixture serves the handler over start on a loopback port of its own.
type browserFixture struct {
	cfg   *config.Config
	start *fakeStarter
	port  int
}

func serveBrowserHandler(t *testing.T, start *fakeStarter) *browserFixture {
	t.Helper()
	return serveBrowserOver(t, start, start)
}

// serveBrowserOver serves the handler over over, with recorder the fixture's start.
func serveBrowserOver(t *testing.T, recorder *fakeStarter, over browserCore) *browserFixture {
	t.Helper()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	f := &browserFixture{cfg: &config.Config{BrowserStart: config.BrowserStart{Origins: []string{listedOrigin}}},
		start: recorder, port: listener.Addr().(*net.TCPAddr).Port}
	server := &http.Server{Handler: &browserHandler{cfg: f.cfg, token: []byte(testToken), port: f.port, core: over}}
	go func() { _ = server.Serve(listener) }()
	t.Cleanup(func() { _ = server.Close() })
	return f
}

const goodBody = `{"repo":"acme/api","path":"internal/foo","commit":"abc1234","prompt":"Tidy this package","context":{"errors":["boom"]}}`

// request is a valid start, with edit applied before it is sent.
func (f *browserFixture) request(t *testing.T, edit func(*http.Request)) *http.Request {
	t.Helper()
	req, err := http.NewRequest(http.MethodPost, "http://127.0.0.1:"+strconv.Itoa(f.port)+browserStartPath, strings.NewReader(goodBody))
	if err != nil {
		t.Fatal(err)
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("X-Qrouton-Token", testToken)
	if edit != nil {
		edit(req)
	}
	return req
}

// read is a GET of path with the token, with edit applied before it is sent.
func (f *browserFixture) read(t *testing.T, path string, edit func(*http.Request)) *http.Request {
	t.Helper()
	req, err := http.NewRequest(http.MethodGet, "http://127.0.0.1:"+strconv.Itoa(f.port)+path, nil)
	if err != nil {
		t.Fatal(err)
	}
	req.Header.Set("X-Qrouton-Token", testToken)
	if edit != nil {
		edit(req)
	}
	return req
}

type reply struct {
	status int
	header http.Header
	body   map[string]any
	raw    string
}

func send(t *testing.T, req *http.Request) reply {
	t.Helper()
	resp, err := http.DefaultTransport.RoundTrip(req)
	if err != nil {
		t.Fatal(err)
	}
	defer resp.Body.Close()
	raw, _ := io.ReadAll(resp.Body)
	r := reply{status: resp.StatusCode, header: resp.Header, raw: string(raw)}
	if len(raw) > 0 {
		if err := json.Unmarshal(raw, &r.body); err != nil {
			t.Fatalf("body %q is not JSON: %v", raw, err)
		}
	}
	return r
}

func (r reply) refused(t *testing.T, status int, reason string) {
	t.Helper()
	if r.status != status {
		t.Fatalf("status %d, want %d: %s", r.status, status, r.raw)
	}
	refusal, _ := r.body["error"].(map[string]any)
	if len(r.body) != 1 || len(refusal) != 2 || refusal["reason"] != reason || refusal["message"] == "" {
		t.Fatalf("body %s, want only error.reason %s and error.message", r.raw, reason)
	}
}

func (r reply) corsHeaders() []string {
	var names []string
	for name := range r.header {
		if strings.HasPrefix(name, "Access-Control-") {
			names = append(names, name)
		}
	}
	return names
}

// Catches DNS rebinding: a page on another name that resolves to loopback must
// not reach the starter, whatever else it sends.
func TestAHostOtherThanLoopbackAndThisPortIsForbidden(t *testing.T) {
	f := serveBrowserHandler(t, &fakeStarter{})
	p := strconv.Itoa(f.port)
	for _, host := range []string{"localhost:" + p, "127.0.0.1:" + p} {
		if r := send(t, f.request(t, func(req *http.Request) { req.Host = host })); r.status != http.StatusCreated {
			t.Fatalf("Host %q = %d: %s", host, r.status, r.raw)
		}
	}
	calls := f.start.calls.Load()
	other := strconv.Itoa(f.port + 1)
	for _, host := range []string{"evil.example:" + p, "localhost.evil.example:" + p, "127.0.0.1.nip.io:" + p,
		"localhost:" + other, "[::1]:" + p, "localhost", "LOCALHOST:" + p} {
		send(t, f.request(t, func(req *http.Request) { req.Host = host })).refused(t, http.StatusForbidden, "FORBIDDEN_HOST")
	}
	if f.start.calls.Load() != calls {
		t.Fatal("a forbidden Host reached the starter")
	}
}

// Catches an empty Host passing: HTTP/1.0 lets a request leave it out.
func TestAnEmptyHostIsForbidden(t *testing.T) {
	f := serveBrowserHandler(t, &fakeStarter{})
	conn, err := net.Dial("tcp", "127.0.0.1:"+strconv.Itoa(f.port))
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	fmt.Fprintf(conn, "POST %s HTTP/1.0\r\nContent-Type: application/json\r\nX-Qrouton-Token: %s\r\nContent-Length: %d\r\n\r\n%s",
		browserStartPath, testToken, len(goodBody), goodBody)
	head, _ := io.ReadAll(conn)
	if !strings.HasPrefix(string(head), "HTTP/1.0 403") || !strings.Contains(string(head), "FORBIDDEN_HOST") || f.start.calls.Load() != 0 {
		t.Fatalf("an empty Host got %q", head)
	}
}

// Catches the checks running out of order: a bad Host with no token must say
// Host, so nothing about the token leaks to a rebinding page.
func TestABadHostWithNoTokenIsForbiddenNotUnauthenticated(t *testing.T) {
	f := serveBrowserHandler(t, &fakeStarter{})
	send(t, f.request(t, func(req *http.Request) {
		req.Host = "evil.example:" + strconv.Itoa(f.port)
		req.Header.Del("X-Qrouton-Token")
	})).refused(t, http.StatusForbidden, "FORBIDDEN_HOST")
}

// Catches a page off the list reading a response, reading the session list, or
// getting a preflight through: it gets no CORS header at all.
func TestAnUnlistedOriginIsForbiddenWithNoCORSHeaders(t *testing.T) {
	f := serveBrowserHandler(t, &fakeStarter{})
	for _, origin := range []string{"https://evil.example", "null", "http://localhost:5174"} {
		for _, method := range []string{http.MethodPost, http.MethodOptions, http.MethodGet} {
			r := send(t, f.request(t, func(req *http.Request) {
				req.Method = method
				req.Header.Set("Origin", origin)
				if method == http.MethodGet {
					req.URL.Path, req.Body = browserListPath, http.NoBody
				}
			}))
			r.refused(t, http.StatusForbidden, "FORBIDDEN_ORIGIN")
			if names := r.corsHeaders(); len(names) != 0 {
				t.Fatalf("%s from %q carried %v", method, origin, names)
			}
		}
	}
	r := send(t, f.request(t, func(req *http.Request) { req.Header["Origin"] = []string{listedOrigin, "https://evil.example"} }))
	r.refused(t, http.StatusForbidden, "FORBIDDEN_ORIGIN")
	if f.start.calls.Load() != 0 || f.start.reads.Load() != 0 {
		t.Fatal("an unlisted origin reached the core")
	}
}

// Catches a preflight that grants more than the spec's four headers, one that
// leaves out GET so the game cannot list, or one that needs the token or a
// known path, neither of which a preflight's answer may depend on.
func TestAListedPreflightGetsExactlyTheFourHeaders(t *testing.T) {
	f := serveBrowserHandler(t, &fakeStarter{})
	for _, path := range []string{browserStartPath, browserListPath, browserGetPrefix + "cleanup-foo-4f3a", "/elsewhere"} {
		r := send(t, f.request(t, func(req *http.Request) {
			req.Method, req.URL.Path = http.MethodOptions, path
			req.Header.Set("Origin", listedOrigin)
			req.Header.Del("X-Qrouton-Token")
			req.Header.Set("Access-Control-Request-Method", "GET")
		}))
		if r.status != http.StatusNoContent {
			t.Fatalf("preflight to %s = %d: %s", path, r.status, r.raw)
		}
		want := map[string]string{
			"Access-Control-Allow-Origin":  listedOrigin,
			"Access-Control-Allow-Methods": "GET, POST",
			"Access-Control-Allow-Headers": "Content-Type, X-Qrouton-Token",
			"Vary":                         "Origin",
		}
		for name, value := range want {
			if got := r.header.Values(name); len(got) != 1 || got[0] != value {
				t.Fatalf("%s: %s = %v, want %q", path, name, got, value)
			}
		}
		if names := r.corsHeaders(); len(names) != 3 {
			t.Fatalf("preflight to %s carried %v", path, names)
		}
	}
}

// Catches the token check being skipped for a request with no Origin, such as curl.
func TestARequestWithoutOriginStillNeedsTheToken(t *testing.T) {
	f := serveBrowserHandler(t, &fakeStarter{})
	send(t, f.request(t, func(req *http.Request) { req.Header.Del("X-Qrouton-Token") })).
		refused(t, http.StatusUnauthorized, "UNAUTHENTICATED")
}

// Catches a token check that a missing, wrong or same-length forgery passes.
func TestAMissingOrWrongTokenIsUnauthenticated(t *testing.T) {
	f := serveBrowserHandler(t, &fakeStarter{})
	sameLength := strings.Repeat("f", len(testToken))
	for name, edit := range map[string]func(*http.Request){
		"missing":     func(req *http.Request) { req.Header.Del("X-Qrouton-Token") },
		"empty":       func(req *http.Request) { req.Header.Set("X-Qrouton-Token", "") },
		"wrong":       func(req *http.Request) { req.Header.Set("X-Qrouton-Token", "guess") },
		"same length": func(req *http.Request) { req.Header.Set("X-Qrouton-Token", sameLength) },
		"prefix":      func(req *http.Request) { req.Header.Set("X-Qrouton-Token", testToken[:32]) },
		"twice":       func(req *http.Request) { req.Header.Add("X-Qrouton-Token", testToken) },
	} {
		r := send(t, f.request(t, edit))
		r.refused(t, http.StatusUnauthorized, "UNAUTHENTICATED")
		if strings.Contains(r.raw, testToken) {
			t.Fatalf("%s: the refusal names the token", name)
		}
	}
	if f.start.calls.Load() != 0 {
		t.Fatal("a bad token reached the starter")
	}
}

// Catches a request the endpoint should refuse before it reaches the core.
func TestTheRequestItselfIsCheckedAfterTheToken(t *testing.T) {
	f := serveBrowserHandler(t, &fakeStarter{})
	send(t, f.request(t, func(req *http.Request) {
		req.Method, req.Body, req.URL.Path = http.MethodGet, http.NoBody, "/elsewhere"
		req.Header.Set("Content-Type", "text/plain")
		req.Header.Del("X-Qrouton-Token")
	})).refused(t, http.StatusUnauthorized, "UNAUTHENTICATED")
	r := send(t, f.request(t, func(req *http.Request) { req.Method = http.MethodGet; req.Body = http.NoBody }))
	r.refused(t, http.StatusMethodNotAllowed, "METHOD_NOT_ALLOWED")
	if r.header.Get("Allow") != "POST, OPTIONS" {
		t.Fatalf("Allow = %q", r.header.Get("Allow"))
	}
	send(t, f.request(t, func(req *http.Request) { req.URL.Path = "/elsewhere" })).refused(t, http.StatusNotFound, "NOT_FOUND")
	send(t, f.request(t, func(req *http.Request) { req.Header.Set("Content-Type", "text/plain") })).
		refused(t, http.StatusUnsupportedMediaType, "UNSUPPORTED_MEDIA_TYPE")
	big := `{"repo":"acme/api","prompt":"` + strings.Repeat("a", 129<<10) + `"}`
	send(t, f.request(t, func(req *http.Request) {
		req.Body, req.ContentLength = io.NopCloser(strings.NewReader(big)), int64(len(big))
	})).refused(t, http.StatusRequestEntityTooLarge, "BODY_TOO_LARGE")
	send(t, f.request(t, func(req *http.Request) {
		req.Body, req.ContentLength = io.NopCloser(strings.NewReader(big)), -1
	})).refused(t, http.StatusRequestEntityTooLarge, "BODY_TOO_LARGE")
	for name, body := range map[string]string{
		"unknown key":   `{"repo":"acme/api","extra":1}`,
		"trailing data": goodBody + `{}`,
		"not JSON":      `{"repo":`,
	} {
		t.Run(name, func(t *testing.T) {
			send(t, f.request(t, func(req *http.Request) {
				req.Body, req.ContentLength = io.NopCloser(strings.NewReader(body)), int64(len(body))
			})).refused(t, http.StatusBadRequest, "INVALID_REQUEST")
		})
	}
	if f.start.calls.Load() != 0 {
		t.Fatal("a refused request reached the starter")
	}
	if r := send(t, f.request(t, func(req *http.Request) { req.Header.Set("Content-Type", "application/json; charset=utf-8") })); r.status != http.StatusCreated {
		t.Fatalf("JSON with a charset = %d: %s", r.status, r.raw)
	}
}

// Catches a body that reaches the core with a field dropped or renamed, or a
// start the core cannot tag as the browser's and its page's.
func TestAStartReachesTheCoreAndAnswers201(t *testing.T) {
	start := &fakeStarter{got: make(chan core.StartRequest, 1)}
	f := serveBrowserHandler(t, start)
	r := send(t, f.request(t, nil))
	if r.status != http.StatusCreated || len(r.body) != 3 || r.body["session"] != "cleanup-foo-4f3a" ||
		r.body["name"] != "foo (api)" || r.body["branch"] != "chore/cleanup-foo-4f3a" {
		t.Fatalf("start = %d: %s", r.status, r.raw)
	}
	got := <-start.got
	if got.Repo != "acme/api" || got.Path != "internal/foo" || got.Commit != "abc1234" || got.Prompt != "Tidy this package" ||
		!bytes.Equal(got.Context, []byte(`{"errors":["boom"]}`)) || got.Via != session.StartViaBrowser || got.Origin != "" {
		t.Fatalf("the core got %+v (context %s)", got, got.Context)
	}
	send(t, f.request(t, func(req *http.Request) { req.Header.Set("Origin", listedOrigin) }))
	if got := <-start.got; got.Via != session.StartViaBrowser || got.Origin != listedOrigin {
		t.Fatalf("a start from %s reached the core as %q from %q", listedOrigin, got.Via, got.Origin)
	}
}

// Catches a branch that is dropped between the JSON and the core, and one the
// core's own rules refuse that does not come back as a 400 naming the field.
func TestABranchInTheBodyReachesTheCoreAndAnInvalidOneIsA400(t *testing.T) {
	start := &fakeStarter{got: make(chan core.StartRequest, 1)}
	f := serveBrowserHandler(t, start)
	body := `{"repo":"acme/api","path":"internal/foo","commit":"abc1234","prompt":"Tidy","branch":"feat/tidy-foo"}`
	r := send(t, f.request(t, func(req *http.Request) {
		req.Body, req.ContentLength = io.NopCloser(strings.NewReader(body)), int64(len(body))
	}))
	if r.status != http.StatusCreated {
		t.Fatalf("a branch in the body = %d: %s", r.status, r.raw)
	}
	if got := <-start.got; got.Branch != "feat/tidy-foo" {
		t.Fatalf("the core got branch %q", got.Branch)
	}

	root := t.TempDir()
	hub := NewHub()
	kernel := core.New(core.Options{Root: root, Config: &config.Config{Root: root}}, NewRemote(hub), hub)
	t.Cleanup(kernel.Shutdown)
	validating := serveBrowserOver(t, &fakeStarter{}, kernel.Assembly)
	bad := `{"repo":"acme/api","path":"internal/foo","commit":"abc1234","prompt":"Tidy","branch":"feat/a..b"}`
	r = send(t, validating.request(t, func(req *http.Request) {
		req.Body, req.ContentLength = io.NopCloser(strings.NewReader(bad)), int64(len(bad))
	}))
	r.refused(t, http.StatusBadRequest, "INVALID_REQUEST")
	if msg, _ := r.body["error"].(map[string]any)["message"].(string); !strings.Contains(msg, "branch") {
		t.Fatalf("the refusal does not name the field: %q", msg)
	}
}

// Catches a name that is dropped between the JSON and the core, and one the
// core's own rules refuse that does not come back as a 400 naming the field.
func TestANameInTheBodyReachesTheCoreAndAnInvalidOneIsA400(t *testing.T) {
	start := &fakeStarter{got: make(chan core.StartRequest, 1)}
	f := serveBrowserHandler(t, start)
	body := `{"repo":"acme/api","path":"internal/foo","commit":"abc1234","prompt":"Tidy","name":"Tidy foo"}`
	r := send(t, f.request(t, func(req *http.Request) {
		req.Body, req.ContentLength = io.NopCloser(strings.NewReader(body)), int64(len(body))
	}))
	if r.status != http.StatusCreated {
		t.Fatalf("a name in the body = %d: %s", r.status, r.raw)
	}
	if got := <-start.got; got.Name != "Tidy foo" {
		t.Fatalf("the core got name %q", got.Name)
	}

	root := t.TempDir()
	hub := NewHub()
	kernel := core.New(core.Options{Root: root, Config: &config.Config{Root: root}}, NewRemote(hub), hub)
	t.Cleanup(kernel.Shutdown)
	validating := serveBrowserOver(t, &fakeStarter{}, kernel.Assembly)
	bad := `{"repo":"acme/api","path":"internal/foo","commit":"abc1234","prompt":"Tidy","name":"a\u0001b"}`
	r = send(t, validating.request(t, func(req *http.Request) {
		req.Body, req.ContentLength = io.NopCloser(strings.NewReader(bad)), int64(len(bad))
	}))
	r.refused(t, http.StatusBadRequest, "INVALID_REQUEST")
	if msg, _ := r.body["error"].(map[string]any)["message"].(string); !strings.Contains(msg, "name") {
		t.Fatalf("the refusal does not name the field: %q", msg)
	}
}

// Catches a refusal whose status or body drifts from the spec's table, or an
// unmapped failure that loses the core's text.
func TestEachCoreRefusalGetsItsStatusAndBody(t *testing.T) {
	for _, tc := range []struct {
		err    error
		status int
		reason string
	}{
		{fmt.Errorf("%w: prompt too long", core.ErrInvalidStart), http.StatusBadRequest, "INVALID_REQUEST"},
		{core.ErrUnknownRepository, http.StatusBadRequest, "UNKNOWN_REPOSITORY"},
		{core.ErrSessionExists, http.StatusConflict, "SESSION_EXISTS"},
		{fmt.Errorf("acme/api: %w", session.ErrBranchExists), http.StatusConflict, "BRANCH_EXISTS"},
		{launch.ErrNoRunnerInstalled, http.StatusConflict, "NO_RUNNER"},
		{core.ErrStartBusy, http.StatusTooManyRequests, "START_BUSY"},
		{core.ErrShuttingDown, http.StatusServiceUnavailable, "SHUTTING_DOWN"},
		{core.UnknownSession("gone"), http.StatusNotFound, "NOT_FOUND"},
		{errors.New("git clone failed: exit status 128"), http.StatusInternalServerError, "UNKNOWN"},
	} {
		f := serveBrowserHandler(t, &fakeStarter{err: tc.err})
		r := send(t, f.request(t, nil))
		r.refused(t, tc.status, tc.reason)
		if msg := r.body["error"].(map[string]any)["message"]; msg != tc.err.Error() {
			t.Fatalf("%v reached the page as %q", tc.err, msg)
		}
	}
}

// Catches a 9 KiB prompt refused by the HTTP layer rather than the core's rule.
func TestAPromptOverTheCoresLimitReachesTheCore(t *testing.T) {
	start := &fakeStarter{err: fmt.Errorf("%w: prompt must be at most 8 KiB", core.ErrInvalidStart)}
	f := serveBrowserHandler(t, start)
	body := `{"repo":"acme/api","path":"x","commit":"abc1234","prompt":"` + strings.Repeat("a", 9<<10) + `"}`
	send(t, f.request(t, func(req *http.Request) {
		req.Body, req.ContentLength = io.NopCloser(strings.NewReader(body)), int64(len(body))
	})).refused(t, http.StatusBadRequest, "INVALID_REQUEST")
	if start.calls.Load() != 1 {
		t.Fatal("a 9 KiB prompt did not reach the core")
	}
}

// Catches a listed page that cannot read its answer: success and refusal alike,
// and the list and one session, carry the origin it was sent from.
func TestAListedOriginCanReadEveryAnswer(t *testing.T) {
	for _, start := range []*fakeStarter{{}, {err: core.ErrSessionExists}} {
		f := serveBrowserHandler(t, start)
		r := send(t, f.request(t, func(req *http.Request) { req.Header.Set("Origin", listedOrigin) }))
		if r.header.Get("Access-Control-Allow-Origin") != listedOrigin || r.header.Get("Vary") != "Origin" {
			t.Fatalf("%d from a listed origin carried %v", r.status, r.header)
		}
	}
	f := serveBrowserHandler(t, &fakeStarter{})
	for _, path := range []string{browserListPath, browserGetPrefix + "cleanup-foo-4f3a"} {
		r := send(t, f.read(t, path, func(req *http.Request) { req.Header.Set("Origin", listedOrigin) }))
		if r.header.Get("Access-Control-Allow-Origin") != listedOrigin || r.header.Get("Vary") != "Origin" {
			t.Fatalf("GET %s = %d from a listed origin carried %v", path, r.status, r.header)
		}
	}
}

// Catches origins cached at listen time: removing one from the live config
// refuses it on the very next request.
func TestAnOriginRemovedFromTheLiveConfigIsRefusedNext(t *testing.T) {
	f := serveBrowserHandler(t, &fakeStarter{})
	withOrigin := func(req *http.Request) { req.Header.Set("Origin", listedOrigin) }
	if r := send(t, f.request(t, withOrigin)); r.status != http.StatusCreated {
		t.Fatalf("listed origin = %d", r.status)
	}
	next := f.cfg.Snapshot()
	next.BrowserStart.Origins = []string{"http://localhost:9999"}
	f.cfg.Replace(next)
	send(t, f.request(t, withOrigin)).refused(t, http.StatusForbidden, "FORBIDDEN_ORIGIN")
}

// Catches a listener reachable from the network, or a missing token file that
// is not made private and reused.
func TestServeBrowserListensOnLoopbackWithAPrivateReusedToken(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	p := serve(t, nil)
	if err := p.ServeBrowser(&config.Config{BrowserStart: config.BrowserStart{Origins: []string{listedOrigin}}}, 0); err != nil {
		t.Fatal(err)
	}
	addr := p.browserAddress().(*net.TCPAddr)
	if !addr.IP.Equal(net.IPv4(127, 0, 0, 1)) || addr.Port == 0 {
		t.Fatalf("the endpoint listens on %v", addr)
	}
	info, err := os.Stat(config.BrowserTokenPath())
	if err != nil {
		t.Fatal(err)
	}
	written, _ := os.ReadFile(config.BrowserTokenPath())
	if info.Mode().Perm() != 0o600 || !browserTokenShape(string(written)) {
		t.Fatalf("token file %v holds %q", info.Mode().Perm(), written)
	}
	again, err := config.BrowserToken()
	if err != nil || again != string(written) {
		t.Fatalf("the next start read %q, %v", again, err)
	}
}

func browserTokenShape(s string) bool {
	if len(s) != 64 {
		return false
	}
	for _, c := range s {
		if !strings.ContainsRune("0123456789abcdef", c) {
			return false
		}
	}
	return true
}

// Catches a token file another user can read being served anyway.
func TestServeBrowserRefusesATokenFileOthersCanRead(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	if err := os.MkdirAll(filepath.Dir(config.BrowserTokenPath()), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(config.BrowserTokenPath(), []byte(testToken), 0o644); err != nil {
		t.Fatal(err)
	}
	p := serve(t, nil)
	err := p.ServeBrowser(&config.Config{BrowserStart: config.BrowserStart{Origins: []string{listedOrigin}}}, 0)
	if !errors.Is(err, config.ErrBrowserTokenMode) || !strings.Contains(err.Error(), "644") || strings.Contains(err.Error(), testToken) {
		t.Fatalf("ServeBrowser over a 0644 token = %v", err)
	}
	if p.browserAddress() != nil {
		t.Fatal("something listens after a refused token")
	}
}

// Catches a relaunch leaving the endpoint down: the workbench it replaces still
// holds the port when this one starts, and lets it go a moment later. Also
// catches a log line for every retry rather than one for the wait.
func TestServeBrowserWaitsForATakenPortAndServesOnceItFrees(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	logged := captureLog(t)
	taken := listenLoopback(t)
	port := taken.Addr().(*net.TCPAddr).Port
	p := serve(t, nil)
	if err := p.ServeBrowser(browserConfig(), port); err != nil {
		t.Fatalf("ServeBrowser over a taken port = %v", err)
	}
	time.Sleep(4 * browserRetryFirst)
	if p.browserAddress() != nil {
		t.Fatal("the endpoint serves while another listener holds its port")
	}
	_ = taken.Close()
	for deadline := time.Now().Add(5 * time.Second); p.browserAddress() == nil; time.Sleep(10 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatal("the endpoint never came up once its port freed")
		}
	}
	token, err := config.BrowserToken()
	if err != nil {
		t.Fatal(err)
	}
	f := &browserFixture{port: port}
	r := send(t, f.request(t, func(req *http.Request) {
		req.Method = http.MethodOptions
		req.Header.Set("X-Qrouton-Token", token)
	}))
	http.DefaultTransport.(*http.Transport).CloseIdleConnections()
	if r.status != http.StatusNoContent {
		t.Fatalf("the endpoint answered %d: %s", r.status, r.raw)
	}
	lines := browserLogLines(logged.String())
	if len(lines) != 2 || !strings.Contains(lines[0], "retrying") || !strings.Contains(lines[0], "address already in use") ||
		!strings.Contains(lines[1], "serving on 127.0.0.1:"+strconv.Itoa(port)) {
		t.Fatalf("logged %q", lines)
	}
}

// Catches Close waiting out the retries, or leaving their goroutine or a
// listener behind, including one a retry binds as Close runs.
func TestCloseStopsWaitingForATakenPortAndLeavesItFree(t *testing.T) {
	defer goleak.VerifyNone(t, goleak.IgnoreCurrent())
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	captureLog(t)
	for i := range 8 {
		before := goleak.IgnoreCurrent()
		taken := listenLoopback(t)
		port := taken.Addr().(*net.TCPAddr).Port
		p := serve(t, nil)
		if err := p.ServeBrowser(browserConfig(), port); err != nil {
			t.Fatalf("ServeBrowser over a taken port = %v", err)
		}
		// Odd rounds free the port so a retry can bind as Close runs; the
		// pause moves Close across the first retry.
		if i%2 == 1 {
			_ = taken.Close()
		}
		time.Sleep(time.Duration(i) * browserRetryFirst / 4)
		closed := make(chan struct{})
		go func() {
			p.Close()
			close(closed)
		}()
		select {
		case <-closed:
		case <-time.After(time.Second):
			t.Fatalf("round %d: Close waited on the retries", i)
		}
		// Checked before the port frees, since a retry left running would
		// bind it then, find the server closed and end on its own.
		if err := goleak.Find(before); err != nil {
			t.Fatalf("round %d: Close left a goroutine behind: %v", i, err)
		}
		_ = taken.Close()
		listener, err := net.Listen("tcp", "127.0.0.1:"+strconv.Itoa(port))
		if err != nil {
			t.Fatalf("round %d: Close left the port taken: %v", i, err)
		}
		_ = listener.Close()
	}
}

// Catches a failure other than a taken port being retried: it returns at once,
// as it always has, and nothing waits on it.
func TestServeBrowserFailsAtOnceOnAnyOtherListenError(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	logged := captureLog(t)
	p := serve(t, nil)
	if err := p.ServeBrowser(browserConfig(), 65536); err == nil || errors.Is(err, syscall.EADDRINUSE) {
		t.Fatalf("ServeBrowser on an invalid port = %v", err)
	}
	p.mu.Lock()
	retrying := p.browserRetry != nil
	p.mu.Unlock()
	if retrying || p.browserAddress() != nil || logged.String() != "" {
		t.Fatalf("a failed listen left a retry %v, an address %v, a log %q", retrying, p.browserAddress(), logged.String())
	}
}

func browserConfig() *config.Config {
	return &config.Config{BrowserStart: config.BrowserStart{Origins: []string{listedOrigin}}}
}

// listenLoopback holds a loopback port of its own until the test closes it or ends.
func listenLoopback(t *testing.T) net.Listener {
	t.Helper()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = listener.Close() })
	return listener
}

func browserLogLines(logged string) []string {
	var lines []string
	for _, line := range strings.Split(logged, "\n") {
		if strings.Contains(line, "browser start:") {
			lines = append(lines, line)
		}
	}
	return lines
}

// captureLog sends the standard logger to a buffer until the test ends.
func captureLog(t *testing.T) *lockedBuffer {
	t.Helper()
	logged := &lockedBuffer{}
	log.SetOutput(logged)
	t.Cleanup(func() { log.SetOutput(os.Stderr) })
	return logged
}

// lockedBuffer is a log destination a test can read while loggers still write.
type lockedBuffer struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

func (b *lockedBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Write(p)
}

func (b *lockedBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

// Catches Close tearing the listener down under a request it has not answered,
// or leaving the port or a goroutine behind.
func TestCloseAnswersABlockedStartWith503AndFreesThePort(t *testing.T) {
	defer goleak.VerifyNone(t, goleak.IgnoreCurrent())
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	entered := make(chan struct{}, 1)
	p, _ := serveStarts(t, installed, blockedCreate(entered))
	if err := p.ServeBrowser(&config.Config{BrowserStart: config.BrowserStart{Origins: []string{listedOrigin}}}, 0); err != nil {
		t.Fatal(err)
	}
	port := p.browserAddress().(*net.TCPAddr).Port
	token, err := config.BrowserToken()
	if err != nil {
		t.Fatal(err)
	}
	f := &browserFixture{port: port}
	req := f.request(t, func(req *http.Request) { req.Header.Set("X-Qrouton-Token", token) })
	answered := make(chan reply, 1)
	go func() {
		resp, err := http.DefaultTransport.RoundTrip(req)
		if err != nil {
			answered <- reply{status: -1, raw: err.Error()}
			return
		}
		defer resp.Body.Close()
		raw, _ := io.ReadAll(resp.Body)
		answered <- reply{status: resp.StatusCode, raw: string(raw)}
	}()
	arrives(t, entered, "the POST never reached create")
	closed := make(chan struct{})
	go func() {
		p.Close()
		close(closed)
	}()
	select {
	case <-closed:
	case <-time.After(5 * time.Second):
		p.core.CancelStarts()
		<-closed
		t.Fatal("Close waited on a POST in flight")
	}
	select {
	case r := <-answered:
		if r.status != http.StatusServiceUnavailable || !strings.Contains(r.raw, "SHUTTING_DOWN") {
			t.Fatalf("the blocked POST got %d: %s", r.status, r.raw)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("the blocked POST was never answered")
	}
	listener, err := net.Listen("tcp", "127.0.0.1:"+strconv.Itoa(port))
	if err != nil {
		t.Fatalf("Close left the port taken: %v", err)
	}
	_ = listener.Close()
	http.DefaultTransport.(*http.Transport).CloseIdleConnections()
}

// Catches a Close that waits on a response the client has stopped reading, which
// would hold the workbench open until the client hangs up.
func TestCloseDropsAResponseStalledPastTheGrace(t *testing.T) {
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	writing := make(chan struct{}, 1)
	stalled := http.HandlerFunc(func(w http.ResponseWriter, _ *http.Request) {
		writing <- struct{}{}
		chunk := make([]byte, 64<<10)
		for {
			if _, err := w.Write(chunk); err != nil {
				return
			}
		}
	})
	p := &InProcess{browserGrace: 50 * time.Millisecond}
	if err := p.serveBrowser(listener, stalled); err != nil {
		t.Fatal(err)
	}
	peer, err := net.Dial("tcp", listener.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer peer.Close()
	if _, err := fmt.Fprint(peer, "GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n"); err != nil {
		t.Fatal(err)
	}
	arrives(t, writing, "the request never reached the handler")

	closed := make(chan struct{})
	go func() {
		p.closeBrowser()
		close(closed)
	}()
	select {
	case <-closed:
	case <-time.After(5 * time.Second):
		_ = peer.Close()
		<-closed
		t.Fatal("Close waited on a client that stopped reading")
	}
}
