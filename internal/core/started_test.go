package core

import (
	"bytes"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/agentevent"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/kieranajp/qrouton/prompts"
)

const (
	originA = "http://localhost:5173"
	originB = "http://localhost:5174"
)

type fakeStartedPulls map[string]status.PullRequestList

func (f fakeStartedPulls) rows(root string) status.PullRequestList { return f[root] }

type startedFixture struct {
	core  *Core
	root  string
	pulls fakeStartedPulls
	at    time.Time
}

func newStartedFixture(t *testing.T) *startedFixture {
	t.Helper()
	root := t.TempDir()
	client := newFakeClient()
	c := New(Options{Root: root, Config: &config.Config{Root: root}, GitHubCredential: signedOut}, client, emitFunc(client.Emit))
	t.Cleanup(c.Shutdown)
	pulls := fakeStartedPulls{}
	c.Assembly.started.pulls = pulls
	return &startedFixture{core: c, root: root, pulls: pulls, at: time.Date(2026, 12, 8, 16, 0, 0, 0, time.UTC)}
}

func browserStart(origin string) *session.StartRecord {
	return &session.StartRecord{Via: session.StartViaBrowser, Origin: origin, Path: "internal/foo", Commit: "abc1234"}
}

// seed writes a session started at f.at plus minutes, under record.
func (f *startedFixture) seed(t *testing.T, slug string, minutes int, record *session.StartRecord) string {
	t.Helper()
	dir := filepath.Join(f.root, slug)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	m := session.Manifest{Name: slug + " (api)", Slug: slug, CreatedAt: f.at.Add(time.Duration(minutes) * time.Minute), Start: record,
		Repos: []session.ManifestRepo{{Org: "acme", Name: "api", Role: session.RepoRoleEditing, Branch: "chore/" + slug, WorktreePath: "src/api"}}}
	if err := session.WriteManifest(dir, m); err != nil {
		t.Fatal(err)
	}
	return dir
}

func (f *startedFixture) slugs(t *testing.T, scope StartedScope) []string {
	t.Helper()
	listed, err := f.core.Assembly.ListStarted(scope)
	if err != nil {
		t.Fatal(err)
	}
	slugs := []string{}
	for _, s := range listed {
		slugs = append(slugs, s.Slug)
	}
	return slugs
}

func (f *startedFixture) get(t *testing.T, slug string) StartedSession {
	t.Helper()
	got, err := f.core.Assembly.GetStarted(slug, StartedScope{AnyOrigin: true})
	if err != nil {
		t.Fatal(err)
	}
	return got
}

// Catches an origin seeing another origin's starts, or a caller with no origin
// missing any of them.
func TestStartedSessionsAreScopedToTheOriginThatStartedThem(t *testing.T) {
	t.Parallel()
	f := newStartedFixture(t)
	f.seed(t, "from-a", 0, browserStart(originA))
	f.seed(t, "from-b", 1, browserStart(originB))
	f.seed(t, "from-curl", 2, browserStart(""))
	for _, tc := range []struct {
		scope StartedScope
		want  []string
	}{
		{StartedScope{Origin: originA}, []string{"from-a"}},
		{StartedScope{Origin: originB}, []string{"from-b"}},
		{StartedScope{Origin: "http://localhost:9999"}, []string{}},
		{StartedScope{AnyOrigin: true}, []string{"from-curl", "from-b", "from-a"}},
	} {
		if got := f.slugs(t, tc.scope); !slices.Equal(got, tc.want) {
			t.Fatalf("%+v lists %v, want %v", tc.scope, got, tc.want)
		}
	}
	if _, err := f.core.Assembly.GetStarted("from-a", StartedScope{Origin: originB}); !errors.Is(err, ErrNotFound) {
		t.Fatalf("origin B fetching A's session = %v, want not found", err)
	}
	if got, err := f.core.Assembly.GetStarted("from-a", StartedScope{Origin: originA}); err != nil || got.Slug != "from-a" {
		t.Fatalf("origin A fetching its own = %+v, %v", got, err)
	}
}

// Catches a caller that forgets to scope seeing every origin's starts.
func TestTheZeroStartedScopeSeesOnlyStartsWithoutAnOrigin(t *testing.T) {
	t.Parallel()
	f := newStartedFixture(t)
	f.seed(t, "from-a", 0, browserStart(originA))
	f.seed(t, "from-curl", 1, browserStart(""))
	if got := f.slugs(t, StartedScope{}); !slices.Equal(got, []string{"from-curl"}) {
		t.Fatalf("the zero scope lists %v", got)
	}
	if _, err := f.core.Assembly.GetStarted("from-a", StartedScope{}); !errors.Is(err, ErrNotFound) {
		t.Fatalf("the zero scope fetching an origin's start = %v", err)
	}
}

// Catches the window's own sessions, or a gRPC start, reaching the game's list.
func TestUntaggedAndAPIStartsAreNeverListedOrFetched(t *testing.T) {
	t.Parallel()
	f := newStartedFixture(t)
	f.seed(t, "from-window", 0, nil)
	f.seed(t, "from-api", 1, &session.StartRecord{Via: session.StartViaAPI, Path: "internal/foo", Commit: "abc1234"})
	if got := f.slugs(t, StartedScope{AnyOrigin: true}); len(got) != 0 {
		t.Fatalf("the list holds %v", got)
	}
	for _, slug := range []string{"from-window", "from-api", "no-such-session", "../escape", ""} {
		if _, err := f.core.Assembly.GetStarted(slug, StartedScope{AnyOrigin: true}); !errors.Is(err, ErrNotFound) {
			t.Fatalf("GetStarted(%q) = %v, want not found", slug, err)
		}
	}
}

// Catches a lookup copying the agents of sessions it is not answering for: a
// missing slug, one its scope hides, or one its list leaves out.
func TestAStartedLookupCopiesOnlyTheSessionItAnswersFor(t *testing.T) {
	t.Parallel()
	f := newStartedFixture(t)
	reg := f.core.Sessions
	other := reg.add(f.seed(t, "other-origin", 0, browserStart(originB)), []string{"/bin/cat"}, os.Environ())
	other.agents.begin(agentProviderClaude, 1)
	other.agents.mu.Lock()
	other.agents.now = func() time.Time {
		t.Error("a lookup copied the agents of a session it does not answer for")
		return f.at
	}
	other.agents.mu.Unlock()
	reg.add(f.seed(t, "mine", 1, browserStart(originA)), []string{"/bin/cat"}, os.Environ()).agents.begin(agentProviderClaude, 1)
	for _, slug := range []string{"no-such-session", "other-origin"} {
		if _, err := f.core.Assembly.GetStarted(slug, StartedScope{Origin: originA}); !errors.Is(err, ErrNotFound) {
			t.Fatalf("GetStarted(%q) = %v, want not found", slug, err)
		}
	}
	if got, err := f.core.Assembly.GetStarted("mine", StartedScope{Origin: originA}); err != nil || got.State != startedYourTurn {
		t.Fatalf("GetStarted(mine) = %+v, %v", got, err)
	}
	if got := f.slugs(t, StartedScope{Origin: originA}); !slices.Equal(got, []string{"mine"}) {
		t.Fatalf("origin A lists %v", got)
	}
}

// Catches a field read from the wrong source, such as the path parsed out of
// the description or the repository's default branch.
func TestEachStartedFieldComesFromItsManifest(t *testing.T) {
	t.Parallel()
	f := newStartedFixture(t)
	dir := f.seed(t, "cleanup-foo-1a2b", 0, &session.StartRecord{Via: session.StartViaBrowser, Path: "internal/a at commit b", Commit: "def5678"})
	if err := session.UpdateManifest(dir, func(m session.Manifest) (session.Manifest, error) {
		m.Description = "internal/x at commit 0000000"
		m.Repos[0].DefaultBranch = "main"
		m.Repos = append(m.Repos, session.ManifestRepo{Org: "acme", Name: "web", Role: session.RepoRoleReference, WorktreePath: "src/web"})
		return m, nil
	}); err != nil {
		t.Fatal(err)
	}
	got := f.get(t, "cleanup-foo-1a2b")
	want := StartedSession{Slug: "cleanup-foo-1a2b", Name: "cleanup-foo-1a2b (api)", Repo: "acme/api", Path: "internal/a at commit b",
		Commit: "def5678", Branch: "chore/cleanup-foo-1a2b", CreatedAt: f.at, State: startedUnloaded}
	if got != want {
		t.Fatalf("GetStarted = %+v, want %+v", got, want)
	}
}

// Catches a session the registry holds being reported by its manifest alone.
func TestAStartedStateFollowsTheRegistry(t *testing.T) {
	t.Parallel()
	f := newStartedFixture(t)
	reg := f.core.Sessions
	f.seed(t, "cold", 0, browserStart(""))
	stoppedDir := f.seed(t, "stopped", 1, browserStart(""))
	idleDir := f.seed(t, "idle", 2, browserStart(""))
	reg.add(stoppedDir, []string{"/bin/cat"}, os.Environ()).stop()
	reg.add(idleDir, []string{"/bin/cat"}, os.Environ())
	for slug, want := range map[string]string{"cold": "unloaded", "stopped": "stopped", "idle": "idle"} {
		if got := f.get(t, slug).State; got != want {
			t.Fatalf("%s reads %q, want %q", slug, got, want)
		}
	}
}

// Catches the root agent's state reaching the game unfolded, or folded unlike the rail.
func TestStartedStateFoldsTheRootAgentIntoTheRailsStates(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		summary status.AgentSummary
		want    string
	}{
		{status.AgentSummary{}, "idle"},
		{status.AgentSummary{State: status.AgentStateNeedsYou}, "idle"},
		{status.AgentSummary{Running: true}, "working"},
		{status.AgentSummary{Running: true, State: status.AgentStateWorking}, "working"},
		{status.AgentSummary{Running: true, State: status.AgentStateWaitingAgents}, "working"},
		{status.AgentSummary{Running: true, State: status.AgentStateNeedsYou}, "needs_you"},
		{status.AgentSummary{Running: true, State: status.AgentStateYourTurn}, "your_turn"},
		{status.AgentSummary{Running: true, State: status.AgentStateDone}, "idle"},
		{status.AgentSummary{Running: true, State: status.AgentStateIdle}, "idle"},
	} {
		if got := startedState(tc.summary); got != tc.want {
			t.Fatalf("%+v reads %q, want %q", tc.summary, got, tc.want)
		}
	}
}

// Catches a stage that drops the live lead or the document marks, or takes the
// wrong one when both are set.
func TestAStartedStageIsTheFurthestOfTheLiveLeadAndTheMarks(t *testing.T) {
	t.Parallel()
	f := newStartedFixture(t)
	reg := f.core.Sessions
	plan := func(dir string) {
		plans := filepath.Join(sessionpaths.Thoughts(dir), "plans")
		if err := os.MkdirAll(plans, 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(filepath.Join(plans, "P1-2026-12-08-tidy.md"), []byte("# tidy\n"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	lead := func(dir, typ string) {
		state := reg.add(dir, []string{"/bin/cat"}, os.Environ())
		state.agents.begin(agentProviderClaude, 1)
		state.agents.lifecycle(workbench.DelegatedLifecycleRequest{Provider: agentProviderClaude, Generation: 1,
			Kind: workbench.LifecycleStart, ID: "lead-1", Type: typ})
	}
	lead(f.seed(t, "live-only", 0, browserStart("")), prompts.ResearchLead)
	plan(f.seed(t, "marks-only", 1, browserStart("")))
	both := f.seed(t, "live-behind", 2, browserStart(""))
	plan(both)
	lead(both, prompts.ResearchLead)
	ahead := f.seed(t, "live-ahead", 3, browserStart(""))
	plan(ahead)
	lead(ahead, prompts.ImplementationLead)
	f.seed(t, "neither", 4, browserStart(""))
	for slug, want := range map[string]string{"live-only": "research", "marks-only": "plan", "live-behind": "plan",
		"live-ahead": "implement", "neither": ""} {
		if got := f.get(t, slug).Stage; got != want {
			t.Fatalf("%s is at stage %q, want %q", slug, got, want)
		}
	}
}

// Catches unread read from anything but the rail's own attention, kept once the
// agent stops, or a live agent's state lost between the registry and the list.
func TestStartedUnreadAndStateFollowTheSnapshotWhileRunning(t *testing.T) {
	t.Parallel()
	f := newStartedFixture(t)
	state := f.core.Sessions.add(f.seed(t, "waiting", 0, browserStart("")), []string{"/bin/cat"}, os.Environ())
	check := func(step, wantState string, wantUnread bool) {
		t.Helper()
		if got := f.get(t, "waiting"); got.State != wantState || got.Unread != wantUnread {
			t.Fatalf("%s: state %q unread %v, want %q %v", step, got.State, got.Unread, wantState, wantUnread)
		}
	}
	check("before the agent starts", "idle", false)
	state.agents.begin(agentProviderClaude, 1)
	check("a new agent", "your_turn", false)
	state.agents.apply(workbench.AgentEventRequest{Provider: agentProviderClaude, Generation: 1,
		Hook: agentevent.HookStopFailure, Message: "rate limited"})
	state.agents.attention(1, status.ActivityWaiting)
	check("an agent waiting on the user", "needs_you", true)
	state.agents.exitWithProvider(agentProviderClaude, 0)
	check("an agent that has exited", "idle", false)

	delegating := f.core.Sessions.add(f.seed(t, "delegating", 1, browserStart("")), []string{"/bin/cat"}, os.Environ())
	delegating.agents.begin(agentProviderClaude, 1)
	delegating.agents.lifecycle(workbench.DelegatedLifecycleRequest{Provider: agentProviderClaude, Generation: 1,
		Kind: workbench.LifecycleStart, ID: "lead-1", Type: prompts.ResearchLead})
	if got := f.get(t, "delegating").State; got != "working" {
		t.Fatalf("an agent waiting on its lead reads %q", got)
	}

	codex := f.core.Sessions.add(f.seed(t, "codex", 2, browserStart("")), []string{"/bin/cat"}, os.Environ())
	codex.agents.begin(agentProviderCodex, 1)
	codex.agents.attention(1, status.ActivityWaiting)
	if f.get(t, "codex").Unread {
		t.Fatal("a runner that reports no attention reads unread")
	}
}

// Catches a pull request taken from the wrong row, or an empty one sent as a row.
func TestAStartedPullRequestIsTheDashboardsFirstRow(t *testing.T) {
	t.Parallel()
	f := newStartedFixture(t)
	dir := f.seed(t, "with-pr", 0, browserStart(""))
	f.seed(t, "without-pr", 1, browserStart(""))
	first := status.PullRequest{Repo: "acme/api", Number: 7, Title: "Tidy foo", URL: "https://github.com/acme/api/pull/7", State: "open"}
	f.pulls[dir] = status.PullRequestList{Items: []status.PullRequest{first, {Repo: "acme/api", Number: 8}}}
	if got := f.get(t, "with-pr").PullRequest; got == nil || *got != first {
		t.Fatalf("pullRequest = %+v, want %+v", got, first)
	}
	if got := f.get(t, "without-pr").PullRequest; got != nil {
		t.Fatalf("a session with no pull request carries %+v", got)
	}
}

// Catches a list in scan order, or one whose ties land differently on each poll.
func TestStartedSessionsAreNewestFirstWithTheSlugBreakingTies(t *testing.T) {
	t.Parallel()
	f := newStartedFixture(t)
	f.seed(t, "oldest", 0, browserStart(""))
	f.seed(t, "tie-b", 5, browserStart(""))
	f.seed(t, "tie-a", 5, browserStart(""))
	f.seed(t, "middle", 3, browserStart(""))
	if got := f.slugs(t, StartedScope{AnyOrigin: true}); !slices.Equal(got, []string{"tie-a", "tie-b", "middle", "oldest"}) {
		t.Fatalf("the list runs %v", got)
	}
	tied := []StartedSession{{Slug: "tie-b", CreatedAt: f.at}, {Slug: "tie-a", CreatedAt: f.at}}
	slices.SortFunc(tied, newestFirst)
	if tied[0].Slug != "tie-a" {
		t.Fatalf("a tie scanned in reverse sorts %v", tied)
	}
}

// Catches a start that never records who asked, or records it short.
func TestAStartRecordsWhoAskedInItsManifest(t *testing.T) {
	t.Parallel()
	f := newStartFixture(t)
	req := validStart()
	req.Via, req.Origin = session.StartViaBrowser, originA
	got, err := f.core.Assembly.Start(t.Context(), req)
	if err != nil {
		t.Fatal(err)
	}
	m, err := session.Load(filepath.Join(f.root, got.Slug))
	if err != nil {
		t.Fatal(err)
	}
	want := session.StartRecord{Via: session.StartViaBrowser, Origin: originA, Path: "internal/foo", Commit: "abc1234"}
	if m.Start == nil || *m.Start != want {
		t.Fatalf("the manifest records %+v, want %+v", m.Start, want)
	}
}

// Catches a manifest written before tags existing being listed with anything
// but no tag, or a record that always writes the key.
func TestAnOldManifestWithoutATagListsAsUntagged(t *testing.T) {
	t.Parallel()
	f := newStartedFixture(t)
	dir := f.seed(t, "old-one", 0, browserStart(""))
	raw, err := os.ReadFile(filepath.Join(dir, sessionpaths.ManifestName))
	if err != nil {
		t.Fatal(err)
	}
	if bytes.Contains(raw, []byte(`"tag"`)) {
		t.Fatalf("an untagged start writes a tag key: %s", raw)
	}
	if got := f.get(t, "old-one"); got.Tag != "" {
		t.Fatalf("an old manifest lists as tagged %q", got.Tag)
	}
}
