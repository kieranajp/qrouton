package github

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"github.com/kieranajp/qrouton/internal/config"
	"io"
	"net/http"
	"net/http/httptest"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"sync"
	"testing"
	"time"
)

func TestRefreshReposMergesPartialResultsAndRetainsFailedOwnerCache(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	var paths requestPaths
	client := githubTestClient(t, map[string]string{
		"/users/good": `{"login":"good","type":"Organization"}`,
		"/orgs/good/repos?type=all&per_page=100&page=1": `[{"name":"fresh","pushed_at":"2026-02-01T00:00:00Z"}]`,
		// /users/bad intentionally returns 404.
	}, &paths)
	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })

	cached := []Repo{
		{Org: "good", Name: "stale", PushedAt: time.Date(2025, 1, 1, 0, 0, 0, 0, time.UTC)},
		{Org: "bad", Name: "cached", PushedAt: time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)},
	}
	var complete RefreshMsg
	states := map[string][]RefreshState{}
	for msg := range RefreshRepos(context.Background(), client, "token", []string{"good", "bad"}, time.Minute, cached) {
		states[msg.Owner] = append(states[msg.Owner], msg.State)
		if msg.State == RefreshComplete {
			complete = msg
		}
	}
	if !reflect.DeepEqual(states["good"], []RefreshState{RefreshStarted, RefreshSucceeded}) {
		t.Fatalf("good states = %#v", states["good"])
	}
	if !reflect.DeepEqual(states["bad"], []RefreshState{RefreshStarted, RefreshFailed}) {
		t.Fatalf("bad states = %#v", states["bad"])
	}
	got := []string{complete.Repos[0].ID(), complete.Repos[1].ID()}
	if want := []string{"good/fresh", "bad/cached"}; !reflect.DeepEqual(got, want) {
		t.Fatalf("merged repos = %#v, want %#v", got, want)
	}
}

func TestRefreshOwnerReposCanBeRetriedIndependently(t *testing.T) {
	requests := 0
	client := &http.Client{Transport: roundTripFunc(func(r *http.Request) (*http.Response, error) {
		requests++
		status, body := http.StatusOK, `{"login":"owner","type":"Organization"}`
		if requests == 1 {
			status, body = http.StatusServiceUnavailable, `{}`
		} else if strings.Contains(r.URL.Path, "/repos") {
			body = `[{"name":"recovered"}]`
		}
		return &http.Response{StatusCode: status, Status: http.StatusText(status), Body: io.NopCloser(strings.NewReader(body)), Header: make(http.Header)}, nil
	})}
	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })

	if _, err := RefreshOwnerRepos(context.Background(), client, "token", "owner"); err == nil {
		t.Fatal("first refresh unexpectedly succeeded")
	}
	repos, err := RefreshOwnerRepos(context.Background(), client, "token", "owner")
	if err != nil {
		t.Fatal(err)
	}
	if len(repos) != 1 || repos[0].ID() != "owner/recovered" {
		t.Fatalf("retry repos = %#v", repos)
	}
}

func TestListBranchesPaginatesPastAFullPageAndStopsAtAShortOne(t *testing.T) {
	var paths requestPaths
	client := githubTestClient(t, map[string]string{
		"/repos/acme/api/branches?per_page=100&page=1": branchPage(pageSize, "p1-"),
		"/repos/acme/api/branches?per_page=100&page=2": branchPage(3, "p2-"),
	}, &paths)
	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })

	names, err := ListBranches(context.Background(), client, "token", "acme", "api")
	if err != nil {
		t.Fatal(err)
	}
	if len(names) != pageSize+3 {
		t.Fatalf("branches = %d, want %d", len(names), pageSize+3)
	}
	wantPaths := []string{
		"/repos/acme/api/branches?per_page=100&page=1",
		"/repos/acme/api/branches?per_page=100&page=2",
	}
	if got := paths.snapshot(); !reflect.DeepEqual(got, wantPaths) {
		t.Fatalf("requests = %#v, want %#v (page 3 must never be asked for)", got, wantPaths)
	}
}

func TestListBranchesReportsAFailedLookup(t *testing.T) {
	var paths requestPaths
	client := githubTestClient(t, map[string]string{}, &paths) // /repos/acme/api/branches 404s
	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })

	if _, err := ListBranches(context.Background(), client, "token", "acme", "api"); err == nil {
		t.Fatal("ListBranches invented a result from a failed lookup")
	}
}

func branchPage(n int, prefix string) string {
	names := make([]struct {
		Name string `json:"name"`
	}, n)
	for i := range names {
		names[i].Name = fmt.Sprintf("%s%d", prefix, i)
	}
	b, _ := json.Marshal(names)
	return string(b)
}

type roundTripFunc func(*http.Request) (*http.Response, error)

func (f roundTripFunc) RoundTrip(r *http.Request) (*http.Response, error) { return f(r) }

type requestPaths struct {
	mu    sync.Mutex
	paths []string
}

func (p *requestPaths) append(path string) {
	p.mu.Lock()
	defer p.mu.Unlock()
	p.paths = append(p.paths, path)
}

func (p *requestPaths) snapshot() []string {
	p.mu.Lock()
	defer p.mu.Unlock()
	return append([]string(nil), p.paths...)
}

func githubTestClient(t *testing.T, responses map[string]string, paths *requestPaths) *http.Client {
	t.Helper()
	return &http.Client{Transport: roundTripFunc(func(r *http.Request) (*http.Response, error) {
		uri := r.URL.RequestURI()
		paths.append(uri)
		body, ok := responses[uri]
		status := http.StatusOK
		if !ok {
			status, body = http.StatusNotFound, `{"message":"Not Found"}`
		}
		return &http.Response{
			StatusCode: status,
			Status:     http.StatusText(status),
			Body:       io.NopCloser(strings.NewReader(body)),
			Header:     make(http.Header),
		}, nil
	})}
}

func TestSortReposByActivityNewestPushFirst(t *testing.T) {
	oldest := time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)
	newest := oldest.Add(24 * time.Hour)
	repos := []Repo{
		{Org: "b", Name: "old", PushedAt: oldest},
		{Org: "z", Name: "new", PushedAt: newest},
		{Org: "a", Name: "also-new", PushedAt: newest},
	}
	SortReposByActivity(repos)
	got := []string{repos[0].ID(), repos[1].ID(), repos[2].ID()}
	want := []string{"a/also-new", "z/new", "b/old"}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("order = %#v, want %#v", got, want)
	}
}

func TestFetchOwnerReposUsesAuthenticatedEndpointForPersonalOwner(t *testing.T) {
	var paths requestPaths
	client := githubTestClient(t, map[string]string{
		"/users/kieranajp": `{"login":"kieranajp","type":"User"}`,
		"/user":            `{"login":"kieranajp"}`,
		"/user/repos?affiliation=owner&visibility=all&per_page=100&page=1": `[{"name":"private-repo","ssh_url":"git@example/repo","default_branch":"main"}]`,
	}, &paths)

	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })
	login := ""
	repos, err := fetchOwnerRepos(context.Background(), client, "token", "kieranajp", &login)
	if err != nil {
		t.Fatal(err)
	}
	if len(repos) != 1 || repos[0].Org != "kieranajp" || repos[0].Name != "private-repo" {
		t.Fatalf("unexpected repos: %#v", repos)
	}
	wantPaths := []string{
		"/users/kieranajp",
		"/user",
		"/user/repos?affiliation=owner&visibility=all&per_page=100&page=1",
	}
	gotPaths := paths.snapshot()
	if !reflect.DeepEqual(gotPaths, wantPaths) {
		t.Fatalf("requests = %#v, want %#v", gotPaths, wantPaths)
	}
}

func TestFetchOwnerReposIncludesCollaboratorReposForAnotherPersonalOwner(t *testing.T) {
	var paths requestPaths
	client := githubTestClient(t, map[string]string{
		"/users/edelarose": `{"login":"edelarose","type":"User"}`,
		"/user":            `{"login":"kieranajp"}`,
		"/users/edelarose/repos?type=owner&per_page=100&page=1": `[
			{"name":"public-repo","ssh_url":"git@example/public","owner":{"login":"edelarose"}}
		]`,
		"/user/repos?affiliation=collaborator&visibility=all&per_page=100&page=1": `[
			{"name":"bottle-tonight","ssh_url":"git@example/bottle","owner":{"login":"edelarose"}},
			{"name":"public-repo","ssh_url":"git@example/public","owner":{"login":"edelarose"}},
			{"name":"someone-elses","ssh_url":"git@example/other","owner":{"login":"other"}}
		]`,
	}, &paths)

	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })
	login := ""
	repos, err := fetchOwnerRepos(context.Background(), client, "token", "edelarose", &login)
	if err != nil {
		t.Fatal(err)
	}
	if got := repoIDs(repos); !reflect.DeepEqual(got, []string{"edelarose/public-repo", "edelarose/bottle-tonight"}) {
		t.Fatalf("repos = %#v, want the owner's public and collaborator repositories", got)
	}
	wantPaths := []string{
		"/users/edelarose",
		"/user",
		"/users/edelarose/repos?type=owner&per_page=100&page=1",
		"/user/repos?affiliation=collaborator&visibility=all&per_page=100&page=1",
	}
	if got := paths.snapshot(); !reflect.DeepEqual(got, wantPaths) {
		t.Fatalf("requests = %#v, want %#v", got, wantPaths)
	}
}

func TestFetchOwnerReposUsesOrganizationEndpoint(t *testing.T) {
	var paths requestPaths
	client := githubTestClient(t, map[string]string{
		"/users/lifesum": `{"login":"lifesum","type":"Organization"}`,
		"/orgs/lifesum/repos?type=all&per_page=100&page=1": `[]`,
	}, &paths)

	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })
	login := ""
	if _, err := fetchOwnerRepos(context.Background(), client, "token", "lifesum", &login); err != nil {
		t.Fatal(err)
	}
	want := []string{"/users/lifesum", "/orgs/lifesum/repos?type=all&per_page=100&page=1"}
	gotPaths := paths.snapshot()
	if !reflect.DeepEqual(gotPaths, want) {
		t.Fatalf("requests = %#v, want %#v", gotPaths, want)
	}
}

func TestRepoIDIncludesOrganization(t *testing.T) {
	if got := (Repo{Org: "acme", Name: "api"}).ID(); got != "acme/api" {
		t.Fatalf("Repo.ID() = %q", got)
	}
}

func TestAuthenticatedLoginNamesTheAccountTheTokenBelongsTo(t *testing.T) {
	var paths requestPaths
	client := githubTestClient(t, map[string]string{
		"/user": `{"login":"kieranajp"}`,
	}, &paths)
	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })

	login, err := AuthenticatedLogin(context.Background(), client, "token")
	if err != nil {
		t.Fatal(err)
	}
	if login != "kieranajp" {
		t.Fatalf("login = %q, want %q", login, "kieranajp")
	}
}

func TestAuthenticatedLoginReportsAFailedLookup(t *testing.T) {
	var paths requestPaths
	client := githubTestClient(t, map[string]string{}, &paths)
	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })

	if _, err := AuthenticatedLogin(context.Background(), client, "token"); err == nil {
		t.Fatal("AuthenticatedLogin invented a login from a failed lookup")
	}
}

// Owner discovery resolves a personal owner through the same lookup, so the
// shared implementation must still answer it.
func TestRefreshOwnerReposStillResolvesTheAuthenticatedUsersOwnRepos(t *testing.T) {
	var paths requestPaths
	client := githubTestClient(t, map[string]string{
		"/users/kieranajp": `{"login":"kieranajp","type":"User"}`,
		"/user":            `{"login":"kieranajp"}`,
		"/user/repos?affiliation=owner&visibility=all&per_page=100&page=1": `[{"name":"qrouton"}]`,
	}, &paths)
	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })

	repos, err := RefreshOwnerRepos(context.Background(), client, "token", "kieranajp")
	if err != nil {
		t.Fatal(err)
	}
	if len(repos) != 1 || repos[0].Name != "qrouton" {
		t.Fatalf("repos = %#v, want the authenticated user's own", repos)
	}
}

func TestRefreshReposDropsOwnersNoLongerConfigured(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	var paths requestPaths
	client := githubTestClient(t, map[string]string{
		"/users/kept": `{"login":"kept","type":"Organization"}`,
		"/orgs/kept/repos?type=all&per_page=100&page=1": `[{"name":"fresh","pushed_at":"2026-02-01T00:00:00Z"}]`,
	}, &paths)
	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })

	cached := []Repo{{Org: "gone", Name: "orphan", PushedAt: time.Date(2026, 1, 1, 0, 0, 0, 0, time.UTC)}}
	var complete RefreshMsg
	for msg := range RefreshRepos(context.Background(), client, "token", []string{"kept"}, time.Minute, cached) {
		if msg.State == RefreshComplete {
			complete = msg
		}
	}
	if got := repoIDs(complete.Repos); !reflect.DeepEqual(got, []string{"kept/fresh"}) {
		t.Fatalf("repos = %#v, want the configured owner's alone", got)
	}
	if got, _, ok := CachedRepos([]string{"kept"}); !ok || !reflect.DeepEqual(repoIDs(got), []string{"kept/fresh"}) {
		t.Fatalf("cache = %#v (found %v), want the configured owner's alone", repoIDs(got), ok)
	}
}

func repoIDs(repos []Repo) []string {
	out := make([]string, 0, len(repos))
	for _, repo := range repos {
		out = append(out, repo.ID())
	}
	return out
}
func seedRepoCache(t *testing.T, orgs []string, owners map[string]OwnerRepos) {
	t.Helper()
	b, err := json.Marshal(repoCache{SchemaVersion: cacheSchemaVersion, Orgs: orgs, Owners: owners})
	if err != nil {
		t.Fatal(err)
	}
	if err := os.MkdirAll(filepath.Dir(config.CachePath()), cacheDirMode); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(config.CachePath(), b, cacheFileMode); err != nil {
		t.Fatal(err)
	}
}

// An expired token fails every owner, and the list the picker draws is then
// exactly the one it already had. Re-stamping it as fetched now would tell the
// user a week-old list is current.
func TestRefreshReposLeavesEveryTimestampAloneWhenEveryOwnerFails(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	var paths requestPaths
	client := githubTestClient(t, nil, &paths) // every owner 404s
	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })

	orgs := []string{"acme", "globex"}
	fetched := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	seedRepoCache(t, orgs, map[string]OwnerRepos{
		"acme":   {FetchedAt: fetched, Repos: []Repo{{Org: "acme", Name: "api"}}},
		"globex": {FetchedAt: fetched, Repos: []Repo{{Org: "globex", Name: "web"}}},
	})
	cached, _, _ := CachedRepos(orgs)
	for range RefreshRepos(context.Background(), client, "token", orgs, time.Minute, cached) {
	}

	owners, ok := CachedOwnerRepos(orgs)
	if !ok {
		t.Fatal("a wholly failed refresh discarded the cache")
	}
	for _, owner := range orgs {
		if got := owners[owner].FetchedAt; !got.Equal(fetched) {
			t.Fatalf("%s fetched at %s, want the cache left at %s", owner, got, fetched)
		}
	}
	if _, at, _ := CachedRepos(orgs); !at.Equal(fetched) {
		t.Fatalf("aggregate fetched at %s, want %s", at, fetched)
	}
}

func TestRefreshReposAdvancesOnlyTheOwnersThatFetched(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	var paths requestPaths
	client := githubTestClient(t, map[string]string{
		"/users/good": `{"login":"good","type":"Organization"}`,
		"/orgs/good/repos?type=all&per_page=100&page=1": `[{"name":"fresh","pushed_at":"2026-02-01T00:00:00Z"}]`,
		// /users/bad intentionally returns 404.
	}, &paths)
	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })

	orgs := []string{"good", "bad"}
	fetched := time.Date(2026, 1, 2, 3, 4, 5, 0, time.UTC)
	seedRepoCache(t, orgs, map[string]OwnerRepos{
		"good": {FetchedAt: fetched, Repos: []Repo{{Org: "good", Name: "stale"}}},
		"bad":  {FetchedAt: fetched, Repos: []Repo{{Org: "bad", Name: "cached"}}},
	})
	cached, _, _ := CachedRepos(orgs)
	started := time.Now()
	for range RefreshRepos(context.Background(), client, "token", orgs, time.Minute, cached) {
	}

	owners, ok := CachedOwnerRepos(orgs)
	if !ok {
		t.Fatal("a partly failed refresh discarded the cache")
	}
	if owners["good"].FetchedAt.Before(started) {
		t.Fatalf("good fetched at %s, want a successful refetch stamped after %s", owners["good"].FetchedAt, started)
	}
	if got := repoIDs(owners["good"].Repos); !reflect.DeepEqual(got, []string{"good/fresh"}) {
		t.Fatalf("good repos = %#v", got)
	}
	if got := owners["bad"].FetchedAt; !got.Equal(fetched) {
		t.Fatalf("bad fetched at %s, want the cache left at %s", got, fetched)
	}
	if got := repoIDs(owners["bad"].Repos); !reflect.DeepEqual(got, []string{"bad/cached"}) {
		t.Fatalf("bad repos = %#v", got)
	}
	if _, at, _ := CachedRepos(orgs); !at.Equal(fetched) {
		t.Fatalf("aggregate fetched at %s, want the oldest owner's %s", at, fetched)
	}
}

func TestCachedReposReadsACachePredatingPerOwnerTimestampsAsAbsent(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	orgs := []string{"acme"}
	if err := os.MkdirAll(filepath.Dir(config.CachePath()), cacheDirMode); err != nil {
		t.Fatal(err)
	}
	flat := `{"schemaVersion":2,"fetchedAt":"2026-01-02T03:04:05Z","orgs":["acme"],"repos":[{"name":"api","org":"acme"}]}`
	if err := os.WriteFile(config.CachePath(), []byte(flat), cacheFileMode); err != nil {
		t.Fatal(err)
	}
	repos, at, ok := CachedRepos(orgs)
	if ok || repos != nil || !at.IsZero() {
		t.Fatalf("CachedRepos = %#v, %s, %v; want a flat cache to read as absent", repos, at, ok)
	}
}

func TestWriteRepoCacheStampsEveryListedOwner(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	orgs := []string{"acme", "globex"}
	started := time.Now()
	if err := WriteRepoCache(orgs, []Repo{{Org: "acme", Name: "api"}}); err != nil {
		t.Fatal(err)
	}
	owners, ok := CachedOwnerRepos(orgs)
	if !ok {
		t.Fatal("WriteRepoCache wrote nothing readable")
	}
	for _, owner := range orgs {
		if owners[owner].FetchedAt.Before(started) {
			t.Fatalf("%s fetched at %s, want a stamp after %s", owner, owners[owner].FetchedAt, started)
		}
	}
	if got := repoIDs(owners["acme"].Repos); !reflect.DeepEqual(got, []string{"acme/api"}) {
		t.Fatalf("acme repos = %#v", got)
	}
	if len(owners["globex"].Repos) != 0 {
		t.Fatalf("globex repos = %#v, want an owner with nothing to be empty", owners["globex"].Repos)
	}
}

// An empty PATH is how a gh that cannot answer is reproduced deterministically.
func TestTokenFallsBackToTheEnvironmentWhenGhCannotAnswer(t *testing.T) {
	t.Setenv("PATH", "")
	t.Setenv("GITHUB_TOKEN", "env-token")
	got, err := TokenContext(t.Context())
	if err != nil || got != "env-token" {
		t.Fatalf("TokenContext() = %q, %v; want %q", got, err, "env-token")
	}
	t.Setenv("GITHUB_TOKEN", "")
	if got, err := TokenContext(t.Context()); !errors.Is(err, ErrNoToken) {
		t.Fatalf("TokenContext() = %q, %v; want %v", got, err, ErrNoToken)
	}
}

func fakeGH(t *testing.T, script string) {
	t.Helper()
	dir := t.TempDir()
	if script != "" {
		if err := os.WriteFile(filepath.Join(dir, ghBin), []byte("#!/bin/sh\n"+script+"\n"), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	t.Setenv("PATH", dir)
}

func TestResolveCredentialFollowsTheOrderTokenReads(t *testing.T) {
	cases := []struct {
		name, script, env string
		want              Credential
		token             string
	}{
		{"cli answers", "echo gho_cli", "env-token", CredentialCLI, "gho_cli"},
		{"cli signed out, env token", "exit 1", "env-token", CredentialEnv, "env-token"},
		{"no gh, env token", "", "env-token", CredentialEnv, "env-token"},
		{"no gh, no token", "", "", CredentialMissing, ""},
		{"gh signed out, no token", "exit 1", "", CredentialSignedOut, ""},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			fakeGH(t, tc.script)
			t.Setenv(tokenEnvVar, tc.env)
			if got, token := ResolveCredential(context.Background()); got != tc.want || token != tc.token {
				t.Fatalf("ResolveCredential() = %q, %q, want %q, %q", got, token, tc.want, tc.token)
			}
		})
	}
}

func TestResolveCredentialAsksGHOnce(t *testing.T) {
	calls := filepath.Join(t.TempDir(), "calls")
	fakeGH(t, "echo run >> "+calls+"\necho gho_cli")
	ResolveCredential(context.Background())
	got, err := os.ReadFile(calls)
	if err != nil {
		t.Fatal(err)
	}
	if n := strings.Count(string(got), "run"); n != 1 {
		t.Fatalf("gh ran %d times", n)
	}
}

func TestCheckTokenTellsARejectedTokenFromAnUnreachableGitHub(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.Header.Get(authorizationHeader) {
		case bearerPrefix + "good":
			fmt.Fprint(w, `{"login":"octocat"}`)
		case bearerPrefix + "busy":
			w.WriteHeader(http.StatusServiceUnavailable)
		default:
			w.WriteHeader(http.StatusUnauthorized)
		}
	}))
	oldBase := githubAPIBase
	githubAPIBase = server.URL
	t.Cleanup(func() { githubAPIBase = oldBase })
	client := &http.Client{Timeout: time.Second}

	for _, tc := range []struct {
		token, login string
		want         TokenCheck
	}{
		{"good", "octocat", TokenValid},
		{"bad", "", TokenRejected},
		{"busy", "", TokenUnreachable},
	} {
		if got, login := CheckToken(context.Background(), client, tc.token); got != tc.want || login != tc.login {
			t.Errorf("CheckToken(%q) = %q, %q, want %q, %q", tc.token, got, login, tc.want, tc.login)
		}
	}

	server.Close()
	if got, _ := CheckToken(context.Background(), client, "good"); got != TokenUnreachable {
		t.Fatalf("a closed server answered %q, want %q", got, TokenUnreachable)
	}
}

func TestGetJSONSendsTheTokenOnlyWhenOneIsGiven(t *testing.T) {
	var auth []string
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		auth = append(auth, r.Header.Get(authorizationHeader))
		if r.Header.Get(acceptHeader) != acceptGitHubJSON || r.Header.Get("X-Extra") != "1" {
			t.Errorf("headers = %v", r.Header)
		}
		fmt.Fprint(w, `{"login":"octocat"}`)
	}))
	defer server.Close()
	for _, token := range []string{"", "secret"} {
		var out struct{ Login string }
		extra := http.Header{"X-Extra": {"1"}}
		if _, _, err := GetJSON(context.Background(), server.Client(), server.URL, token, extra, &out); err != nil || out.Login != "octocat" {
			t.Fatalf("GetJSON(%q) = %+v, %v", token, out, err)
		}
	}
	if len(auth) != 2 || auth[0] != "" || auth[1] != bearerPrefix+"secret" {
		t.Fatalf("Authorization headers = %q", auth)
	}
}

func TestGetJSONMapsRejectionAndAbsence(t *testing.T) {
	for _, tc := range []struct {
		status int
		want   error
	}{
		{http.StatusUnauthorized, ErrTokenRejected},
		{http.StatusNotFound, ErrNotFound},
	} {
		server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			w.WriteHeader(tc.status)
		}))
		var out any
		_, _, err := GetJSON(context.Background(), server.Client(), server.URL, "t", nil, &out)
		server.Close()
		if !errors.Is(err, tc.want) {
			t.Errorf("status %d: err = %v, want %v", tc.status, err, tc.want)
		}
	}
}

func TestRefreshReposFailsAStalledOwnerAloneAndStillCaches(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	client := &http.Client{Transport: roundTripFunc(func(r *http.Request) (*http.Response, error) {
		if strings.Contains(r.URL.Path, "stalled") {
			<-r.Context().Done()
			return nil, r.Context().Err()
		}
		body := `{"login":"good","type":"Organization"}`
		if strings.HasPrefix(r.URL.Path, "/orgs/good/repos") {
			body = `[{"name":"fresh","pushed_at":"2026-02-01T00:00:00Z"}]`
		}
		return &http.Response{StatusCode: http.StatusOK, Status: "200 OK", Body: io.NopCloser(strings.NewReader(body)), Header: make(http.Header)}, nil
	})}
	oldBase := githubAPIBase
	githubAPIBase = "https://api.test"
	t.Cleanup(func() { githubAPIBase = oldBase })

	orgs := []string{"good", "stalled"}
	states := map[string]RefreshState{}
	var complete RefreshMsg
	msgs := RefreshRepos(context.Background(), client, "token", orgs, 50*time.Millisecond, nil)
	deadline := time.After(5 * time.Second)
	for done := false; !done; {
		select {
		case msg, ok := <-msgs:
			if !ok {
				done = true
				break
			}
			states[msg.Owner] = msg.State
			if msg.State == RefreshComplete {
				complete = msg
			}
		case <-deadline:
			t.Fatal("a stalled owner held the refresh past its deadline")
		}
	}
	if states["good"] != RefreshSucceeded || states["stalled"] != RefreshFailed {
		t.Fatalf("states = %#v", states)
	}
	if complete.Err != nil || len(complete.Repos) != 1 || complete.Repos[0].ID() != "good/fresh" {
		t.Fatalf("complete = %#v", complete)
	}
	cached, _, _ := CachedRepos(orgs)
	if len(cached) != 1 || cached[0].ID() != "good/fresh" {
		t.Fatalf("cached = %#v", cached)
	}
}
