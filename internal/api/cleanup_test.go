package api

import (
	"errors"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"unicode/utf8"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/gittest"
	"github.com/kieranajp/qrouton/internal/session"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

// Catches an old window reading half an answer as nothing to lose or being refused its
// clean up, and a new one losing a file, a count, a refusal's code or the state it must send.
func TestCleanupListsFilesOnlyForWindowsThatAskForThem(t *testing.T) {
	b := serveBench(t, func(_ *bench, m *session.Manifest) {
		m.Repos = []session.ManifestRepo{
			{Org: "acme", Name: "api", WorktreePath: "src/api"}, {Org: "acme", Name: "web", WorktreePath: "src/web"},
		}
	})
	sessions := qroutonv1.NewSessionServiceClient(hello(t, b.p))
	api := gittest.Worktree(t, filepath.Join(b.dir, "src", "api"))
	web := gittest.Worktree(t, filepath.Join(b.dir, "src", "web"))
	gittest.WriteFile(t, api, "README.md", "edited")
	// The name is not UTF-8, which some filesystems refuse.
	odd := os.WriteFile(filepath.Join(api, "caf\xe9"), []byte("x"), 0o644) == nil
	index, err := os.ReadFile(filepath.Join(web, ".git", "index"))
	if err != nil {
		t.Fatal(err)
	}
	b.write(t, "src/web/.git/index", "not an index")

	ask := &qroutonv1.SessionServiceUncommittedRequest{Slug: benchSlug}
	if reply, err := sessions.Uncommitted(t.Context(), ask); err == nil {
		t.Fatalf("an old window was told %v and nothing of the repository that failed", reply)
	}
	ask.Files = true
	reply, err := sessions.Uncommitted(t.Context(), ask)
	if err != nil {
		t.Fatal(err)
	}
	if len(reply.Changes) != 1 || !slices.Equal(reply.Repositories, []string{"acme/api"}) || !slices.Equal(reply.Unchecked, []string{"acme/web"}) || reply.State == "" {
		t.Fatalf("a new window was told %v", reply)
	}
	files := reply.Changes[0].Files
	if files[0].Path != "README.md" || files[0].State != "changed" || int(reply.Changes[0].Total) != len(files) {
		t.Fatalf("files = %v", files)
	}
	if odd && (len(files) != 2 || files[1].State != "new" || !utf8.ValidString(files[1].Path)) {
		t.Fatalf("files = %v", files)
	}

	_, err = sessions.Cleanup(t.Context(), &qroutonv1.SessionServiceCleanupRequest{Slug: benchSlug, State: "stale"})
	if status.Code(err) != codes.Aborted || !errors.Is(FromStatus(err), core.ErrCleanupRefused) {
		t.Fatalf("clean up from a stale list = %v", err)
	}
	_, err = sessions.Cleanup(t.Context(), &qroutonv1.SessionServiceCleanupRequest{Slug: benchSlug, Unchecked: true})
	if !errors.Is(FromStatus(err), core.ErrCleanupRefused) {
		t.Fatalf("clean up without a list = %v", err)
	}

	b.write(t, "src/web/.git/index", string(index))
	ask.Files = false
	old, err := sessions.Uncommitted(t.Context(), ask)
	if err != nil || !slices.Equal(old.Repositories, []string{"acme/api"}) || old.Changes != nil || old.State != "" || old.Unchecked != nil {
		t.Fatalf("an old window was told %v, %v", old, err)
	}
	if _, err := sessions.Cleanup(t.Context(), &qroutonv1.SessionServiceCleanupRequest{Slug: benchSlug}); !errors.Is(FromStatus(err), core.ErrCleanupRefused) {
		t.Fatalf("a clean up that nobody was warned about = %v", err)
	}
	ask.Files = true
	if reply, err = sessions.Uncommitted(t.Context(), ask); err != nil {
		t.Fatal(err)
	}
	if _, err := sessions.Cleanup(t.Context(), &qroutonv1.SessionServiceCleanupRequest{Slug: benchSlug, State: reply.State}); err != nil {
		t.Fatalf("a confirmed clean up = %v", err)
	}
	if _, err := os.Stat(b.dir); !os.IsNotExist(err) {
		t.Fatalf("the session is still there: %v", err)
	}
}
