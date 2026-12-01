package api

import (
	"context"
	"io"
	"net/http"
	"net/http/httptest"
	"net/url"
	"os"
	"path/filepath"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
	"go.uber.org/goleak"
)

// toServer sends every request to one test server, whatever host it names.
type toServer struct {
	server *url.URL
	next   http.RoundTripper
}

func (s toServer) RoundTrip(r *http.Request) (*http.Response, error) {
	r = r.Clone(r.Context())
	r.URL.Scheme, r.URL.Host, r.Host = s.server.Scheme, s.server.Host, ""
	return s.next.RoundTrip(r)
}

// Catches a Close that returns while a dashboard refresh can still write
// pulls.json, which after a test's env restore is the user's own cache.
func TestCloseDuringADashboardRefreshWritesNoPullsCacheAfterwards(t *testing.T) {
	defer goleak.VerifyNone(t, goleak.IgnoreCurrent())
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	asked := make(chan struct{}, 1)
	release := make(chan struct{})
	graphQL := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		select {
		case asked <- struct{}{}:
		default:
		}
		select {
		case <-release:
			_, _ = io.WriteString(w, `{"data":{"viewer":{"login":"octocat"}}}`)
		case <-r.Context().Done():
		}
	}))
	defer graphQL.Close()
	server, err := url.Parse(graphQL.URL)
	if err != nil {
		t.Fatal(err)
	}
	transport := &http.Transport{}
	defer transport.CloseIdleConnections()

	root := t.TempDir()
	dir := filepath.Join(root, "pulls")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := session.WriteManifest(dir, session.Manifest{Slug: "pulls", Repos: []session.ManifestRepo{
		{Org: "acme", Name: "web", Role: session.RepoRoleEditing, Branch: "feat/x", WorktreePath: "src/web"},
	}}); err != nil {
		t.Fatal(err)
	}
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	defer os.Remove(socket)
	hub := NewHub()
	kernel := core.New(core.Options{
		Root:             root,
		Config:           &config.Config{Root: root},
		GitHubCredential: func(context.Context) (github.Credential, string) { return github.CredentialCLI, "token" },
		GitHubClient:     &http.Client{Transport: toServer{server: server, next: transport}},
	}, &fakeClient{}, hub)
	p, err := Start(kernel, hub, socket, "test-build")
	if err != nil {
		t.Fatal(err)
	}
	arrives(t, asked, "the dashboard never asked GitHub")

	closed := make(chan struct{})
	go func() {
		p.Close()
		close(closed)
	}()
	select {
	case <-closed:
	case <-time.After(10 * time.Second):
		close(release)
		t.Fatal("Close waited out the GitHub request rather than cancelling it")
	}
	close(release)
	// A refresh Close failed to stop writes moments after GitHub answers.
	time.Sleep(200 * time.Millisecond)
	if _, err := os.Stat(config.PullsCachePath()); !os.IsNotExist(err) {
		t.Fatalf("pulls.json was written after Close returned: %v", err)
	}
}
