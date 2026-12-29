package status

import (
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"syscall"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/gittest"
	"github.com/kieranajp/qrouton/internal/kinds"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/prompts"
)

// sessionDir writes a session directory with the given manifest under a fake
// qrouton root and returns it — the chrome only ever reads.
func sessionDir(t *testing.T, root string, m session.Manifest) string {
	t.Helper()
	dir := filepath.Join(root, m.Slug)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	b, err := json.Marshal(m)
	if err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "qrouton.json"), b, 0o644); err != nil {
		t.Fatal(err)
	}
	return dir
}

func TestReadScratchAssistant(t *testing.T) {
	dir := sessionDir(t, t.TempDir(), session.Manifest{Slug: "lifesum-4f3a", Mode: session.ModeAssistant})
	got := Read(dir)
	want := Fields{
		Mode:                "ASSISTANT",
		Root:                dir,
		Identity:            "lifesum-4f3a",
		Slug:                "lifesum-4f3a",
		Sessions:            []SessionRow{},
		Documents:           []Document{},
		RepositoryDocuments: []RepositoryDocuments{},
		Repos:               []RepoStat{},
		Stickers:            []Sticker{},
		Profiles:            []RunnerProfiles{},
		PullRequests:        PullRequestList{Items: []PullRequest{}},
		Todos:               []TodoItem{},
		TodoDocuments:       []TodoDocument{},
	}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("fields = %#v, want %#v", got, want)
	}
}

func TestReadEscalatedShowsModeNameBranchAndRepos(t *testing.T) {
	root := t.TempDir()
	m := session.Manifest{Slug: "webhook", Name: "webhook retry backoff", Mode: session.ModeRPI,
		Repos: []session.ManifestRepo{
			{Name: "consumer", Org: "org", Role: session.RepoRoleReference, Revision: "41c3", WorktreePath: "src/consumer"},
			{Name: "svc", Org: "org", Branch: "fix/webhook-retry-backoff", WorktreePath: "src/svc"},
		}}
	dir := sessionDir(t, root, m)

	got := Read(dir)
	if got.Mode != "RPI" {
		t.Fatalf("fields = %#v", got)
	}
	if got.Identity != "webhook retry backoff" || got.Branch != "fix/webhook-retry-backoff" {
		t.Fatalf("identity = %q, branch = %q", got.Identity, got.Branch)
	}
	if len(got.Repos) != 2 || got.Repos[0] != (RepoStat{Name: "org/consumer", Role: "reference"}) ||
		got.Repos[1] != (RepoStat{Name: "org/svc", Role: "editing"}) {
		t.Fatalf("manifest repository rows = %+v", got.Repos)
	}
}

// The landing path, before onboarding has chosen a session: the window still has
// to be told something, and no slice in it may be nil.
func TestReadWithoutManifest(t *testing.T) {
	want := Fields{
		Sessions: []SessionRow{}, Documents: []Document{}, RepositoryDocuments: []RepositoryDocuments{}, Repos: []RepoStat{},
		Stickers: []Sticker{}, Profiles: []RunnerProfiles{}, PullRequests: PullRequestList{Items: []PullRequest{}},
		Todos: []TodoItem{}, TodoDocuments: []TodoDocument{},
	}
	if got := Read(t.TempDir()); !reflect.DeepEqual(got, want) {
		t.Fatalf("missing manifest = %#v, want %#v", got, want)
	}
}

func TestReadLeavesSessionSummaryEmptyWithoutSummary(t *testing.T) {
	dir := sessionDir(t, t.TempDir(), session.Manifest{Slug: "quiet", Description: "what assembly wrote"})
	if got := Read(dir).SessionSummary; got != (SessionSummary{}) {
		t.Fatalf("session summary = %#v, want empty", got)
	}
}

func TestReadCopiesSessionSummary(t *testing.T) {
	at := time.Date(2026, 10, 11, 14, 58, 14, 0, time.UTC)
	dir := sessionDir(t, t.TempDir(), session.Manifest{Slug: "told", Description: "what assembly wrote",
		Summary: session.Summary{Text: "Fixing the refund webhook.", Stage: "plan", At: at}})
	want := SessionSummary{Text: "Fixing the refund webhook.", Stage: "plan", At: "2026-10-11T14:58:14Z"}
	if got := Read(dir).SessionSummary; got != want {
		t.Fatalf("session summary = %#v, want %#v", got, want)
	}
}

func TestReadLeavesSessionBriefEmptyWithoutDigest(t *testing.T) {
	dir := sessionDir(t, t.TempDir(), session.Manifest{Slug: "quiet"})
	if got := Read(dir).SessionBrief; got != (SessionBrief{}) {
		t.Fatalf("session brief = %#v, want empty", got)
	}
}

func TestBriefTracksDiskAndFallsBackOnlyWhenAbsent(t *testing.T) {
	root := t.TempDir()
	dir := sessionDir(t, root, session.Manifest{Slug: "work", Digest: session.Digest{Text: "legacy"}})
	other := sessionDir(t, root, session.Manifest{Slug: "other"})
	path := sessionpaths.Brief(dir)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	for _, body := range []string{"## Intent\n" + strings.Repeat("x", 700), "edited", ""} {
		if err := os.WriteFile(path, []byte(body), 0o600); err != nil {
			t.Fatal(err)
		}
		info, err := os.Stat(path)
		if err != nil {
			t.Fatal(err)
		}
		want := SessionBrief{Text: body}
		if body != "" {
			want.At = info.ModTime().UTC().Format(time.RFC3339)
		}
		if got := Read(dir).SessionBrief; got != want {
			t.Fatalf("brief = %#v, want %#v", got, want)
		}
		if got := Read(other).SessionBrief; got != (SessionBrief{}) {
			t.Fatalf("brief leaked: %#v", got)
		}
	}
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	if got := Read(dir).SessionBrief.Text; got != "legacy" {
		t.Fatalf("fallback = %q", got)
	}
}

func TestReadCopiesLegacyDigest(t *testing.T) {
	at := time.Date(2026, 10, 11, 14, 58, 14, 0, time.UTC)
	dir := sessionDir(t, t.TempDir(), session.Manifest{Slug: "told",
		Digest: session.Digest{Text: "Plan written.\nWaiting on approval.", At: at}})
	want := SessionBrief{PlainText: true, Text: "Plan written.\nWaiting on approval.", At: "2026-10-11T14:58:14Z"}
	if got := Read(dir).SessionBrief; got != want {
		t.Fatalf("session brief = %#v, want %#v", got, want)
	}
}

// The slug is how the page addresses a session: its rail row, its window
// surfaces and its documents are all keyed on it.
func TestFieldsCarryTheSessionsSlug(t *testing.T) {
	dir := sessionDir(t, t.TempDir(), session.Manifest{Slug: "extract-billing", Name: "Extract billing"})
	if got := Read(dir).Slug; got != "extract-billing" {
		t.Fatalf("slug = %q, want the manifest's", got)
	}
	if got := Read(t.TempDir()).Slug; got != "" {
		t.Fatalf("a directory with no manifest answered with slug %q", got)
	}
}

// The page reads both off the chrome payload: without them it can name no
// session and attach to no conversation.
func TestTheSlugAndTerminalReachTheWire(t *testing.T) {
	b, err := json.Marshal(Fields{Slug: "extract-billing", Terminal: "term-1"})
	if err != nil {
		t.Fatal(err)
	}
	var keyed map[string]any
	if err := json.Unmarshal(b, &keyed); err != nil {
		t.Fatal(err)
	}
	for key, want := range map[string]string{"slug": "extract-billing", "terminal": "term-1"} {
		if keyed[key] != want {
			t.Fatalf("%q marshalled as %v, want %q", key, keyed[key], want)
		}
	}
}

func TestDocumentsAreClassifiedByArtifactTaxonomyThenFilenamePrefix(t *testing.T) {
	root := t.TempDir()
	dir := sessionDir(t, root, session.Manifest{Slug: "webhook"})
	shared := filepath.Join(dir, "thoughts", "shared")
	kinds := []struct{ path, want string }{
		{"readme.md", "NOTE"},
		{"research/questions-about-p1.md", "RESEARCH"},
		{"research/parity-checklist.md", "RESEARCH"},
		{"research/R7-editor.md", "RESEARCH"},
		{"plans/next-steps.md", "PLAN"},
		{"plans/p002-orchestrated.md", "PLAN"},
		{"specs/S006-gui-workbench.md", "SPEC"},
		{"plans/P006-design-system.md", "PLAN"},
		{"R8-retiring-the-tui.md", "RESEARCH"},
		{"explainers/onboarding.md", "EXPLAINER"},
		{"explainers/E1-billing-flow.md", "EXPLAINER"},
		{"E2-webhook-retries.md", "EXPLAINER"},
		{"todos/notes.md", "TODO"},
		{"T1-rollout.md", "TODO"},
		{"escalation-notes.md", "NOTE"},
	}
	base := time.Now().Add(-time.Hour)
	for i, doc := range kinds {
		full := filepath.Join(shared, doc.path)
		if err := os.MkdirAll(filepath.Dir(full), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(full, []byte("x"), 0o644); err != nil {
			t.Fatal(err)
		}
		mtime := base.Add(time.Duration(i) * time.Minute)
		if err := os.Chtimes(full, mtime, mtime); err != nil {
			t.Fatal(err)
		}
		if got := DocumentKind(doc.path); got != doc.want {
			t.Errorf("DocumentKind(%q) = %q, want %q", doc.path, got, doc.want)
		}
	}

	fields := Read(dir)
	if len(fields.Documents) != len(kinds) {
		t.Fatalf("found %d documents, want %d: %#v", len(fields.Documents), len(kinds), fields.Documents)
	}
	// Newest first: the header announces exactly one.
	for i, got := range fields.Documents {
		doc := kinds[len(kinds)-1-i].path
		if got.Name != filepath.Base(doc) {
			t.Fatalf("document %d = %q, want %q (not newest-first): %#v", i, got.Name, doc, fields.Documents)
		}
		// The path is resolved against the session root, so an absolute one gets
		// past the escape guard.
		if want := filepath.Join("thoughts", "shared", doc); got.Path != want {
			t.Fatalf("document %d is at %q, want %q", i, got.Path, want)
		}
	}
}

func TestReadListsThoughtsFromEachRepositoryInManifestOrder(t *testing.T) {
	root := t.TempDir()
	m := session.Manifest{Slug: "webhook", Repos: []session.ManifestRepo{
		{Name: "api", Org: "acme", WorktreePath: "src/api"},
		{Name: "web", Org: "acme", Role: session.RepoRoleReference, WorktreePath: "src/web"},
		{Name: "empty", Org: "acme", WorktreePath: "src/empty"},
		{Name: "missing-path", Org: "acme"},
	}}
	dir := sessionDir(t, root, m)
	files := map[string]string{
		"src/api/thoughts/plans/P2-api.md":        "# API plan\n",
		"src/api/thoughts/research/R1-api.md":     "# API research\n",
		"src/api/thoughts/research/ignored.txt":   "not a document\n",
		"src/web/thoughts/specs/S3-navigation.md": "# Navigation\n",
		"thoughts/shared/plans/P0-session.md":     "# Session plan\n",
	}
	for name, content := range files {
		path := filepath.Join(dir, name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte(content), 0o644); err != nil {
			t.Fatal(err)
		}
	}

	got := Read(dir).RepositoryDocuments
	if len(got) != 2 || got[0].Name != "api" || got[1].Name != "web" {
		t.Fatalf("repository documents = %#v, want non-empty repositories in manifest order", got)
	}
	want := []struct{ name, path, kind string }{
		{"plans/P2-api.md", filepath.Join("src", "api", "thoughts", "plans", "P2-api.md"), kinds.Plan.Label()},
		{"research/R1-api.md", filepath.Join("src", "api", "thoughts", "research", "R1-api.md"), kinds.Research.Label()},
	}
	if len(got[0].Documents) != len(want) {
		t.Fatalf("api documents = %#v, want %#v", got[0].Documents, want)
	}
	for i, document := range got[0].Documents {
		if document.Title != strings.TrimSpace(strings.TrimPrefix(files[document.Path], "# ")) || document.Name != want[i].name || document.Path != want[i].path || document.Kind != want[i].kind {
			t.Errorf("api document %d = %#v, want name %q, path %q, kind %q", i, document, want[i].name, want[i].path, want[i].kind)
		}
	}
	if documents := got[1].Documents; len(documents) != 1 || documents[0].Name != "specs/S3-navigation.md" || documents[0].Kind != kinds.Spec.Label() {
		t.Fatalf("web documents = %#v", documents)
	}
}

// The rail is drawn before any session is on screen, so this answers from the
// root alone and leaves the workbench's own knowledge to the caller that has it.
func TestSessionsListsEverySessionUnderTheRoot(t *testing.T) {
	root := t.TempDir()
	sessionDir(t, root, session.Manifest{Slug: "flaky-suite", Name: "Flaky suite", Mode: session.ModeAssistant})
	sessionDir(t, root, session.Manifest{Slug: "extract-billing", Name: "Extract billing", Mode: session.ModeRPI,
		Repos: []session.ManifestRepo{{Name: "api", Org: "lifesum"}}})

	rows := Sessions(root)
	if len(rows) != 2 {
		t.Fatalf("listed %d sessions, want 2: %#v", len(rows), rows)
	}
	byslug := map[string]SessionRow{}
	for _, row := range rows {
		byslug[row.Slug] = row
		if row.Terminal != "" || row.Activity != "" {
			t.Fatalf("row %#v claims a conversation; a file scan cannot know that", row)
		}
	}
	if got := byslug["extract-billing"]; got.Name != "Extract billing" || got.Initials != "eb" || got.Mode != "RPI" {
		t.Fatalf("billing row = %#v", got)
	}
	if got := byslug["extract-billing"].Repos; len(got) != 1 || got[0].Name != "lifesum/api" {
		t.Fatalf("billing row repositories = %#v, want the one its manifest names", got)
	}
	if got := byslug["flaky-suite"]; got.Name != "Flaky suite" || got.Initials != "fs" || got.Mode != "ASSISTANT" {
		t.Fatalf("flaky row = %#v", got)
	}
}

func TestSessionRowsCarryTheManifestStickerIdAsWritten(t *testing.T) {
	root := t.TempDir()
	sessionDir(t, root, session.Manifest{Slug: "old", Name: "Old"})
	sessionDir(t, root, session.Manifest{Slug: "known", Name: "Known", Sticker: "bookmark"})
	sessionDir(t, root, session.Manifest{Slug: "unknown", Name: "Unknown", Sticker: "retired"})

	stickers := map[string]string{}
	for _, row := range Sessions(root) {
		stickers[row.Slug] = row.Sticker
	}
	if stickers["old"] != "" || stickers["known"] != "bookmark" || stickers["unknown"] != "retired" {
		t.Fatalf("row stickers = %#v", stickers)
	}
}

// Catches a row that loses its stored icon, or a session from before icons
// reaching the rail without one.
func TestSessionRowsCarryAnIconForStoredAndOlderSessions(t *testing.T) {
	root := t.TempDir()
	stored := session.Manifest{Slug: "stored", Name: "Stored", Icon: session.Icon{Object: "top_hat", Ink: "teal"}}
	older := session.Manifest{Slug: "older", Name: "Older"}
	sessionDir(t, root, stored)
	sessionDir(t, root, older)

	icons := map[string]session.ResolvedIcon{}
	for _, row := range Sessions(root) {
		icons[row.Slug] = row.Icon
	}
	want := session.ResolvedIcon{Object: qroutonv1.SessionObject_SESSION_OBJECT_TOP_HAT, Ink: qroutonv1.SessionInk_SESSION_INK_TEAL}
	if icons["stored"] != want {
		t.Fatalf("stored icon = %+v, want %+v", icons["stored"], want)
	}
	if got := icons["older"]; got.Object == 0 || got.Ink == 0 || got != older.ResolvedIcon() {
		t.Fatalf("older icon = %+v, want %+v", got, older.ResolvedIcon())
	}
}

// Catches the rail building its profile menu without knowing a row's runner or
// which profile it is on.
func TestSessionRowsCarryTheManifestRunnerAndProfile(t *testing.T) {
	root := t.TempDir()
	sessionDir(t, root, session.Manifest{Slug: "s", Name: "S", Runner: "claude", Profile: "work"})
	rows := Sessions(root)
	if len(rows) != 1 || rows[0].Runner != "claude" || rows[0].Profile != "work" {
		t.Fatalf("rows = %#v", rows)
	}
}

// The rail has room for three repository names and counts the rest, so manifest
// order is a ranking: reorder it and truncation keeps an arbitrary three.
func TestSessionRowsCarryRepositoriesInManifestOrder(t *testing.T) {
	root := t.TempDir()
	sessionDir(t, root, session.Manifest{Slug: "webhook", Name: "Webhook retry",
		Repos: []session.ManifestRepo{
			{Name: "svc", Org: "lifesum", Role: session.RepoRoleEditing},
			{Name: "contracts", Org: "lifesum", Role: session.RepoRoleReference},
			{Name: "api", Org: "lifesum", Role: session.RepoRoleEditing},
		}})

	rows := Sessions(root)
	if len(rows) != 1 {
		t.Fatalf("listed %d sessions, want 1: %#v", len(rows), rows)
	}
	want := []SessionRepo{
		{Name: "lifesum/svc", Role: "editing"},
		{Name: "lifesum/api", Role: "editing"},
	}
	if got := rows[0].Repos; !reflect.DeepEqual(got, want) {
		t.Fatalf("row repositories = %#v, want %#v", got, want)
	}
}

func TestSessionRowsKeepLegacyEditingRolesAndOmitReferences(t *testing.T) {
	root := t.TempDir()
	sessionDir(t, root, session.Manifest{Slug: "webhook", Name: "Webhook retry",
		Repos: []session.ManifestRepo{
			{Name: "legacy", Org: "lifesum"},
			{Name: "docs", Org: "lifesum", Role: session.RepoRoleReference},
		}})
	sessionDir(t, root, session.Manifest{Slug: "reference-only", Name: "Reference only",
		Repos: []session.ManifestRepo{{Name: "contracts", Org: "lifesum", Role: session.RepoRoleReference}}})

	rows := map[string]SessionRow{}
	for _, row := range Sessions(root) {
		rows[row.Slug] = row
	}
	if got := rows["webhook"].Repos; !reflect.DeepEqual(got, []SessionRepo{{Name: "lifesum/legacy", Role: "editing"}}) {
		t.Fatalf("legacy row repositories = %#v", got)
	}
	if got := rows["reference-only"].Repos; got == nil || len(got) != 0 {
		t.Fatalf("reference-only row repositories = %#v, want an empty list", got)
	}
}

func TestSessionRowsWithoutRepositoriesCarryAnEmptyList(t *testing.T) {
	root := t.TempDir()
	sessionDir(t, root, session.Manifest{Slug: "bare", Name: "Bare"})

	rows := Sessions(root)
	if len(rows) != 1 {
		t.Fatalf("listed %d sessions, want 1: %#v", len(rows), rows)
	}
	if rows[0].Repos == nil {
		t.Fatal("a session with no repositories carries a nil repository list")
	}
	b, err := json.Marshal(rows[0])
	if err != nil {
		t.Fatal(err)
	}
	var keyed map[string]json.RawMessage
	if err := json.Unmarshal(b, &keyed); err != nil {
		t.Fatal(err)
	}
	if got := string(keyed["repos"]); got != "[]" {
		t.Fatalf("repos marshalled as %s, want []", got)
	}
}

func TestSessionRowsCarryWhenTheyWereLastShown(t *testing.T) {
	root := t.TempDir()
	dir := sessionDir(t, root, session.Manifest{Slug: "extract-billing", Name: "Extract billing"})
	sessionDir(t, root, session.Manifest{Slug: "flaky-suite", Name: "Flaky suite"})
	at := time.Now().Add(-time.Hour).UTC()
	if err := session.MarkOpened(dir, at); err != nil {
		t.Fatal(err)
	}

	for _, row := range Sessions(root) {
		switch row.Slug {
		case "extract-billing":
			if !row.Opened.Equal(at) {
				t.Fatalf("stamped row = %#v, want Opened %v", row, at)
			}
		case "flaky-suite":
			if !row.Opened.IsZero() {
				t.Fatalf("row %#v carries a stamp for a session never shown", row)
			}
		}
	}
}

// sessionDoc writes one document under a session's thoughts tree at an explicit
// mtime; filesystem timestamps are too coarse to order writes by wall clock.
func sessionDoc(t *testing.T, dir, name string, at time.Time) {
	t.Helper()
	path := filepath.Join(dir, "thoughts", "shared", name)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte("x"), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := os.Chtimes(path, at, at); err != nil {
		t.Fatal(err)
	}
}

// Catches the rail count drifting from the document menu: both must list the
// same files, so a count that only saw newer or kinded files would disagree.
func TestDocumentCountsMatchTheDocumentListPerSession(t *testing.T) {
	root := t.TempDir()
	stamp := time.Now().Add(-time.Hour)
	busy := sessionDir(t, root, session.Manifest{Slug: "busy"})
	empty := sessionDir(t, root, session.Manifest{Slug: "empty"})
	if err := session.MarkOpened(busy, stamp); err != nil {
		t.Fatal(err)
	}
	sessionDoc(t, busy, "research/R1-findings.md", stamp.Add(-time.Minute))
	sessionDoc(t, busy, "plans/P1-rollout.md", stamp.Add(time.Minute))
	sessionDoc(t, busy, "notes/scratch.md", stamp.Add(2*time.Minute))
	sessionDoc(t, busy, "scratch.txt", stamp.Add(3*time.Minute))

	counts := DocumentCounts(root)
	if got, want := counts["busy"], len(Read(busy).Documents); got != want || got != 3 {
		t.Fatalf("busy count = %d, menu lists %d, want both 3 whatever the stamp says", got, want)
	}
	if got, measured := counts["empty"]; !measured || got != 0 {
		t.Fatalf("empty count = %d, measured %v; want a measured zero", got, measured)
	}
	if got := len(Read(empty).Documents); got != 0 {
		t.Fatalf("empty menu lists %d documents", got)
	}
}

// Opening the app comes back to the session you were last in, and the rail is
// ordered the same way.
func TestSessionsPutTheMostRecentlyShownFirst(t *testing.T) {
	root := t.TempDir()
	shown := []struct {
		slug string
		ago  time.Duration
	}{
		{slug: "older", ago: 2 * time.Hour},
		{slug: "newer", ago: time.Minute},
	}
	for _, s := range shown {
		dir := sessionDir(t, root, session.Manifest{Slug: s.slug, Name: s.slug})
		if err := session.MarkOpened(dir, time.Now().Add(-s.ago)); err != nil {
			t.Fatal(err)
		}
	}
	// Never shown, and named so that name order alone would put them first.
	sessionDir(t, root, session.Manifest{Slug: "alpha", Name: "alpha"})
	sessionDir(t, root, session.Manifest{Slug: "beta", Name: "beta"})

	var got []string
	for _, row := range Sessions(root) {
		got = append(got, row.Slug)
	}
	want := []string{"newer", "older", "alpha", "beta"}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("rail order = %v, want %v", got, want)
	}
}

func TestInitialsSurviveShortAndPunctuatedNames(t *testing.T) {
	for name, want := range map[string]string{
		"Extract billing service": "eb",
		"webhook":                 "we",
		"a":                       "a",
		"":                        "",
		"lifesum-4f3a":            "l4",
	} {
		if got := initials(name); got != want {
			t.Errorf("initials(%q) = %q, want %q", name, got, want)
		}
	}
}

func TestReposMeasuresEditingRepositoriesAndSkipsReferences(t *testing.T) {
	root := t.TempDir()
	m := session.Manifest{Slug: "webhook", Name: "webhook", Mode: session.ModeRPI,
		Repos: []session.ManifestRepo{
			{Name: "svc", Org: "org", Role: session.RepoRoleEditing, DefaultBranch: "main",
				Branch: "fix/webhook", WorktreePath: "src/svc"},
			{Name: "quiet", Org: "org", Role: session.RepoRoleEditing, DefaultBranch: "main",
				Branch: "fix/webhook", WorktreePath: "src/quiet"},
			{Name: "docs", Org: "org", Role: session.RepoRoleReference, WorktreePath: "src/docs"},
		}}
	dir := sessionDir(t, root, m)

	// svc: one commit ahead of origin/main, adding one line.
	svc := gittest.Worktree(t, filepath.Join(dir, "src", "svc"))
	gittest.WriteFile(t, svc, "invoice.go", "package billing")
	gittest.Run(t, svc, "add", ".")
	gittest.Run(t, svc, "commit", "-m", "port")
	// quiet: one commit ahead, changing nothing.
	quiet := gittest.Worktree(t, filepath.Join(dir, "src", "quiet"))
	gittest.Run(t, quiet, "commit", "--allow-empty", "-m", "nothing")
	// docs: detached, as a reference checkout is.
	docs := gittest.Worktree(t, filepath.Join(dir, "src", "docs"))
	gittest.Run(t, docs, "checkout", "--detach")

	stats := Repos(t.Context(), dir)
	if len(stats) != 3 {
		t.Fatalf("measured %d repositories, want 3", len(stats))
	}
	worktree := func(name string) string { return filepath.Join(dir, "src", name) }
	if stats[0] != (RepoStat{Name: "org/svc", Role: "editing", Path: worktree("svc"),
		Commits: 1, Insertions: 1, Measured: true}) {
		t.Errorf("svc = %#v", stats[0])
	}
	if stats[1] != (RepoStat{Name: "org/quiet", Role: "editing", Path: worktree("quiet"),
		Commits: 1, Measured: true}) {
		t.Errorf("quiet = %#v", stats[1])
	}
	if stats[2] != (RepoStat{Name: "org/docs", Role: "reference", Path: worktree("docs")}) {
		t.Errorf("docs = %#v", stats[2])
	}
}

// An older manifest's blank default branch must never reach git as "origin/".
func TestReposReportsNothingWithoutABaseBranch(t *testing.T) {
	root := t.TempDir()
	dir := sessionDir(t, root, session.Manifest{Slug: "webhook", Mode: session.ModeRPI,
		Repos: []session.ManifestRepo{{Name: "svc", Org: "org", Role: session.RepoRoleEditing,
			WorktreePath: "src/svc"}}})
	gittest.Worktree(t, filepath.Join(dir, "src", "svc"))

	stats := Repos(t.Context(), dir)
	if len(stats) != 1 || stats[0].Measured {
		t.Fatalf("stats = %#v, want an unmeasured repository", stats)
	}
}

// A nil slice marshals as null, which the page's defaults do not defend against
// — it reaches a .length, throws, and unwinds the render before the fields
// registered after it ever run.
func TestEmptySlicesMarshalAsArraysNotNull(t *testing.T) {
	root := t.TempDir()
	dir := sessionDir(t, root, session.Manifest{Slug: "bare", Mode: session.ModeAssistant})

	fields := Read(dir)
	fields.Repos = Repos(t.Context(), dir)

	b, err := json.Marshal(fields)
	if err != nil {
		t.Fatal(err)
	}
	var keyed map[string]json.RawMessage
	if err := json.Unmarshal(b, &keyed); err != nil {
		t.Fatal(err)
	}
	for _, key := range []string{"sessions", "documents", "repositoryDocuments", "repos", "todos"} {
		if string(keyed[key]) == "null" {
			t.Errorf("%q marshalled as null", key)
		}
	}
	// The failure paths are the ones that reach for a bare nil.
	if got := Repos(t.Context(), t.TempDir()); got == nil {
		t.Error("Repos returned nil for a directory with no manifest")
	}
}

func TestArtifactIDIsTheNumberedPrefixTheFilenameStates(t *testing.T) {
	for path, want := range map[string]string{
		"thoughts/shared/plans/P002-2026-08-29-pane-smoke-test.md": "P002",
		"p12_notes.md":     "P12",
		"R001.md":          "R001",
		"S3-shape.md":      "S3",
		"E9-explainer.md":  "E9",
		"plans/notes.md":   "",
		"P-unnumbered.md":  "",
		"P002nodelim.md":   "",
		"draft-P002-do.md": "",
	} {
		if got := ArtifactID(path); got != want {
			t.Errorf("ArtifactID(%q) = %q, want %q", path, got, want)
		}
	}
}

// Every producer starts from EmptyFields, so a slice added to Fields and left
// out of it reaches the page as JSON null.
func TestEmptyFieldsLeavesNoSliceNil(t *testing.T) {
	noNilSlice(t, reflect.ValueOf(EmptyFields()), "EmptyFields()")
	noNilSlice(t, reflect.ValueOf(Read(t.TempDir())), "Read()")
}

func noNilSlice(t *testing.T, v reflect.Value, path string) {
	t.Helper()
	switch v.Kind() {
	case reflect.Slice, reflect.Map:
		if v.IsNil() {
			t.Errorf("%s is nil, and marshals as null", path)
		}
	case reflect.Struct:
		for i := 0; i < v.NumField(); i++ {
			noNilSlice(t, v.Field(i), path+"."+v.Type().Field(i).Name)
		}
	}
}

// A kind filed under a directory has to answer to its filename prefix and carry
// an ID as well, or a new one lands half-wired — and the prefix fails silently.
func TestEveryArtifactKindAnswersToItsDirectoryAndItsFilename(t *testing.T) {
	all := kinds.All()
	if len(kindByDir) != len(all) || len(kindByLetter) != len(all) {
		t.Fatalf("%d kinds share %d directories and %d letters", len(all), len(kindByDir), len(kindByLetter))
	}
	for _, k := range all {
		label := k.Label()
		dir := "thoughts/shared/" + k.Dir + "/notes.md"
		if got := DocumentKind(dir); got != label {
			t.Errorf("DocumentKind(%q) = %q, want %q", dir, got, label)
		}
		for _, name := range []string{k.Letter + "007-shape.md", strings.ToUpper(k.Letter) + "007_shape.md"} {
			if got := DocumentKind(name); got != label {
				t.Errorf("DocumentKind(%q) = %q, want %q", name, got, label)
			}
			if got, want := ArtifactID(name), strings.ToUpper(k.Letter)+"007"; got != want {
				t.Errorf("ArtifactID(%q) = %q, want %q", name, got, want)
			}
		}
	}
	if got := DocumentKind("research/P002-shape.md"); got != kinds.Research.Label() {
		t.Errorf("the filename prefix beat the directory: got %q", got)
	}
	if got := DocumentKind("thoughts/shared/escalation-notes.md"); got != KindNote {
		t.Errorf("DocumentKind of an unclassified document = %q, want %q", got, KindNote)
	}
}

func TestDocumentsAndCountsSkipSyncCopiesAndDotNames(t *testing.T) {
	root := t.TempDir()
	dir := sessionDir(t, root, session.Manifest{Slug: "webhook"})
	stamp := time.Now().Add(-time.Hour)
	if err := session.MarkOpened(dir, stamp); err != nil {
		t.Fatal(err)
	}
	at := stamp.Add(time.Minute)
	sessionDoc(t, dir, "research/R1-findings.md", at)
	for _, name := range []string{
		"research/R9-findings.sync-conflict-20261012-120000-ABCDEFG.md",
		"research/~syncthing~R1-findings.md.tmp.md",
		"research/R1-findings (conflicted copy 2026-10-12).md",
		"research/R1-findings (Conflict 2026-10-12).md",
		"research/.hidden.md",
		".stversions/R1-findings.md",
	} {
		sessionDoc(t, dir, name, at)
	}

	if got := DocumentCounts(root)["webhook"]; got != 1 {
		t.Fatalf("count = %d, want only the real document", got)
	}
	docs := Read(dir).Documents
	if len(docs) != 1 || docs[0].Name != "R1-findings.md" {
		t.Fatalf("documents = %#v, want only R1-findings.md", docs)
	}
}

func TestTheAuditTemplateChoosesAndCarriesEveryTell(t *testing.T) {
	template, err := prompts.Template("audit")
	if err != nil {
		t.Fatal(err)
	}
	var every []string
	for _, tell := range auditTells {
		every = append(every, tell.Heading)
	}
	if got, want := ReadAudit(string(template)).Headings, every; !slices.Equal(got, want) {
		t.Errorf("the audit template chooses %q, want every tell %q", got, want)
	}
	for _, heading := range append([]string{AuditHeadingSummary}, every...) {
		if !strings.Contains(string(template), "\n## "+heading+"\n") {
			t.Errorf("the audit template has no ## %s", heading)
		}
	}
}

func TestMarkdownVariantsAppearInDocumentMenuAndCount(t *testing.T) {
	root := t.TempDir()
	dir := sessionDir(t, root, session.Manifest{Slug: "markdown"})
	stamp := time.Now().Add(-time.Hour)
	for _, name := range []string{"note.MD", "long.markdown"} {
		sessionDoc(t, dir, name, stamp.Add(time.Minute))
	}
	if got := Read(dir).Documents; len(got) != 2 {
		t.Fatalf("supported Markdown omitted from menu: %+v", got)
	}
	if got := DocumentCounts(root)["markdown"]; got != 2 {
		t.Fatalf("supported Markdown omitted from document count: %d", got)
	}
}

func TestCatalogueUsesAnOpeningHeadingThenExplicitTitleAndBoundsTheRead(t *testing.T) {
	root := t.TempDir()
	dir := sessionDir(t, root, session.Manifest{Slug: "titles"})
	if err := os.Symlink(t.TempDir(), sessionpaths.ThoughtsLink(dir)); err != nil {
		t.Fatal(err)
	}
	home := sessionpaths.Thoughts(dir)
	if err := os.MkdirAll(home, 0755); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(home, "P1-filename.md")
	var reader Reader
	for _, tc := range []struct{ text, want string }{
		{"---\ntitle: Stale\n---\n# GPUI on macOS\n", "GPUI on macOS"},
		{"---\ntitle: 'API: Settings'\n---\nBody\n", "API: Settings"},
		{"Body\n\n# Later heading\n", "Untitled"},
		{strings.Repeat("\n", titlePrefixLimit) + "# Too far\n", "Untitled"},
	} {
		if err := os.WriteFile(path, []byte(tc.text), 0644); err != nil {
			t.Fatal(err)
		}
		docs := reader.Read(dir).Documents
		if len(docs) != 1 || docs[0].Title != tc.want || docs[0].Name != "P1-filename.md" || docs[0].ID != "P1" {
			t.Fatalf("got %+v, want the title %q and existing identity", docs, tc.want)
		}
	}
}

func TestCatalogueSkipsExternalLinksAndNonRegularDocuments(t *testing.T) {
	root := t.TempDir()
	dir := sessionDir(t, root, session.Manifest{Slug: "safe", Repos: []session.ManifestRepo{{Name: "api", WorktreePath: "src/api"}}})
	outside := t.TempDir()
	for _, folder := range []string{sessionpaths.Thoughts(dir), sessionpaths.Src(dir), sessionpaths.ThoughtsLink(outside)} {
		if err := os.MkdirAll(folder, 0755); err != nil {
			t.Fatal(err)
		}
	}
	path := filepath.Join(sessionpaths.ThoughtsLink(outside), "private.md")
	if err := os.WriteFile(path, []byte("# Private"), 0644); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(sessionpaths.Src(dir), "api")); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(path, filepath.Join(sessionpaths.Thoughts(dir), "link.md")); err != nil {
		t.Fatal(err)
	}
	if err := syscall.Mkfifo(filepath.Join(sessionpaths.Thoughts(dir), "pipe.md"), 0600); err != nil {
		t.Fatal(err)
	}
	fields := Read(dir)
	if len(fields.Documents) != 0 || len(fields.RepositoryDocuments) != 0 || DocumentCounts(root)["safe"] != 0 {
		t.Fatalf("listed unsafe sources: %+v, %+v", fields.Documents, fields.RepositoryDocuments)
	}
}

func TestRepositoryThoughtsLinkCannotCatalogueTheCheckout(t *testing.T) {
	dir := sessionDir(t, t.TempDir(), session.Manifest{Slug: "linked", Repos: []session.ManifestRepo{{Name: "api", WorktreePath: "src/api"}}})
	repo := filepath.Join(dir, "src", "api")
	if err := os.MkdirAll(repo, 0755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(repo, "README.md"), []byte("# Private"), 0644); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(".", filepath.Join(repo, "thoughts")); err != nil {
		t.Fatal(err)
	}
	if docs := Read(dir).RepositoryDocuments; len(docs) != 0 {
		t.Fatalf("indexed outside thoughts: %+v", docs)
	}
}

// A deck filed as a note gives no sign that it opens as slides.
func TestADeckNoOtherKindClaimsIsListedAsSlides(t *testing.T) {
	const deck = "---\nmarp: true\n---\n# Talk\n"
	dir := sessionDir(t, t.TempDir(), session.Manifest{Slug: "decks"})
	var reader Reader
	for _, tc := range []struct{ name, text, want string }{
		{"talk.md", deck, KindSlides},
		{"talk.md", "# Talk\n", KindNote},
		{"S1-talk.md", deck, kinds.Spec.Label()},
	} {
		sessionDoc(t, dir, tc.name, time.Now())
		path := filepath.Join(sessionpaths.Thoughts(dir), tc.name)
		if err := os.WriteFile(path, []byte(tc.text), 0644); err != nil {
			t.Fatal(err)
		}
		for range 2 {
			docs := reader.Read(dir).Documents
			if len(docs) != 1 || docs[0].Kind != tc.want || docs[0].Title != "Talk" {
				t.Fatalf("%s listed as %+v, want %s", tc.name, docs, tc.want)
			}
		}
		if err := os.Remove(path); err != nil {
			t.Fatal(err)
		}
	}
}

func TestTitleRefreshReusesOnlyUnchangedFiles(t *testing.T) {
	dir := sessionDir(t, t.TempDir(), session.Manifest{Slug: "cached"})
	sessionDoc(t, dir, "note.md", time.Now())
	if err := os.WriteFile(filepath.Join(sessionpaths.Thoughts(dir), "note.md"), []byte("# Original"), 0644); err != nil {
		t.Fatal(err)
	}
	var reader Reader
	original := reader.Read(dir).Documents[0]
	cached := reader.titles[original.Path]
	reader.Read(dir)
	if cached.info == nil || reader.titles[original.Path].info != cached.info {
		t.Fatal("unchanged document was read again")
	}
	path := filepath.Join(dir, original.Path)
	if err := os.WriteFile(path+".tmp", []byte("# Replaced"), 0644); err != nil {
		t.Fatal(err)
	}
	stamp := cached.info.ModTime()
	if err := os.Chtimes(path+".tmp", stamp, stamp); err != nil {
		t.Fatal(err)
	}
	if err := os.Rename(path+".tmp", path); err != nil {
		t.Fatal(err)
	}
	if got := reader.Read(dir).Documents[0].Title; got != "Replaced" {
		t.Fatalf("replacement title = %q", got)
	}
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	reader.Read(dir)
	if len(reader.titles) != 0 {
		t.Fatal("deleted title remained cached")
	}
}
