package core

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/agentevent"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
)

func watchChrome(ctx context.Context, reg *Sessions, root string, cfg *config.Config, publish func(status.Fields), pulls pullRequestSource) {
	watch(ctx, reg, root, cfg, publish, chromeInterval, repoStatInterval,
		railCounts{docs: status.DocumentCounts, todos: status.Todos}, pulls)
}

func watch(ctx context.Context, reg *Sessions, root string, cfg *config.Config, publish func(status.Fields), field, slow time.Duration, count railCounts, pulls pullRequestSource) {
	chrome := newChrome(nil)
	chrome.bindSessions(reg, root, cfg, pulls)
	chrome.poll(ctx, field, slow, count, publish)
}

func pushChrome(reg *Sessions, root string, cfg *config.Config, measured map[string][]status.RepoStat, pulls pullRequestSource, rail railFacts, publish func(status.Fields)) {
	chrome := newChrome(nil)
	chrome.bindSessions(reg, root, cfg, pulls)
	chrome.push(reg.watched(), measured, rail, publish)
}

func TestChromeKeepsAttentionActiveAgentsAndDocCountIndependent(t *testing.T) {
	clock := &activityClock{at: time.Now()}
	root := t.TempDir()
	backgroundRoot := sessionDir(t, root, "background")
	shownRoot := sessionDir(t, root, "onscreen")
	sessionDir(t, root, "cold")
	reg := newSessionsWithActivity(clock.now)
	background := reg.add(backgroundRoot, []string{"/bin/cat"}, os.Environ())
	shown := reg.add(shownRoot, []string{"/bin/cat"}, os.Environ())
	reg.reveal(shown)
	background.agents.begin(agentProviderClaude, 1)
	background.agents.lifecycle(workbench.DelegatedLifecycleRequest{
		Provider: agentProviderClaude, Generation: 1, Kind: workbench.LifecycleStart,
		ID: "lead-1", Type: "qrouton-research-lead",
	})
	background.agents.attention(1, status.ActivityWaiting)
	shown.agents.begin(agentProviderCodex, 2)

	renderer := newFakeClient()
	pushChrome(reg, root, nil, map[string][]status.RepoStat{}, nil, railFacts{docs: map[string]int{"background": 3}}, emitFunc(renderer.Emit).Chrome)
	fields := pushedChrome(t, renderer)
	rows := map[string]status.SessionRow{}
	for _, row := range fields.Sessions {
		rows[row.Slug] = row
	}
	backgroundSummary := rows["background"].Summary
	if backgroundSummary.Attention != status.AgentAttentionUnread || backgroundSummary.Active != 2 ||
		backgroundSummary.Coverage != status.AgentCoverageFull || !backgroundSummary.Running || rows["background"].Docs != 3 {
		t.Fatalf("background row = %+v", rows["background"])
	}
	shownSummary := rows["onscreen"].Summary
	if shownSummary.Attention != status.AgentAttentionUnknown || shownSummary.Active != 1 ||
		shownSummary.Coverage != status.AgentCoverageFull || !shownSummary.Running {
		t.Fatalf("onscreen row = %+v", rows["onscreen"])
	}
	if cold := rows["cold"].Summary; cold.Running || cold.Coverage != status.AgentCoverageNone || cold.Attention != status.AgentAttentionNone {
		t.Fatalf("cold row summary = %+v", cold)
	}
	if tree := agentTree(shown.agents.snapshot(), "", ""); tree.Provider != agentProviderCodex || len(tree.Nodes) != 1 || tree.Coverage != "" {
		t.Fatalf("selected tree = %+v", tree)
	}
}

func TestSelectedRepoStatsFollowTheSelectedSlug(t *testing.T) {
	clock := &activityClock{at: time.Now()}
	root := t.TempDir()
	alphaRoot := sessionDir(t, root, "alpha")
	betaRoot := sessionDir(t, root, "beta")
	reg := newSessionsWithActivity(clock.now)
	alpha := reg.add(alphaRoot, []string{"/bin/cat"}, os.Environ())
	beta := reg.add(betaRoot, []string{"/bin/cat"}, os.Environ())
	alpha.agents.begin(agentProviderClaude, 10)
	beta.agents.begin(agentProviderOpenCode, 20)
	renderer := newFakeClient()
	reference := status.RepoStat{Name: "lifesum/contracts", Role: "reference"}

	reg.reveal(alpha)
	pushChrome(reg, root, nil, map[string][]status.RepoStat{alphaRoot: {reference}}, nil, railFacts{}, emitFunc(renderer.Emit).Chrome)
	fields := pushedChrome(t, renderer)
	if len(fields.Repos) != 1 || fields.Repos[0] != reference {
		t.Fatalf("selected reference stats = %+v", fields.Repos)
	}

	reg.reveal(beta)
	pushChrome(reg, root, nil, map[string][]status.RepoStat{}, nil, railFacts{}, emitFunc(renderer.Emit).Chrome)
	if fields = pushedChrome(t, renderer); len(fields.Repos) != 0 {
		t.Fatalf("beta inherited alpha's stats: %+v", fields.Repos)
	}
}

// fakePulls is the Dashboard as the chrome loop sees it: rows per root, and a
// channel that reports each Request.
type fakePulls struct {
	mu        sync.Mutex
	lists     map[string]status.PullRequestList
	requested chan struct{}
}

func newFakePulls() *fakePulls {
	return &fakePulls{lists: map[string]status.PullRequestList{}, requested: make(chan struct{}, 16)}
}

func (f *fakePulls) rows(root string) status.PullRequestList {
	f.mu.Lock()
	defer f.mu.Unlock()
	if list, ok := f.lists[root]; ok {
		return list
	}
	return status.PullRequestList{Items: []status.PullRequest{}}
}

func (f *fakePulls) Request() {
	select {
	case f.requested <- struct{}{}:
	default:
	}
}

func (f *fakePulls) set(root string, rows ...status.PullRequest) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.lists[root] = status.PullRequestList{Items: rows}
}

func TestCachedPullRequestsReachOnlyTheShownSession(t *testing.T) {
	root := t.TempDir()
	alphaRoot := sessionDir(t, root, "alpha")
	betaRoot := sessionDir(t, root, "beta")
	reg := newSessions()
	alpha := reg.add(alphaRoot, []string{"/bin/cat"}, os.Environ())
	beta := reg.add(betaRoot, []string{"/bin/cat"}, os.Environ())
	renderer := newFakeClient()
	row := status.PullRequest{Repo: "acme/web", Number: 7, Title: "Add pulls", URL: "https://github.com/acme/web/pull/7"}
	pulls := newFakePulls()
	pulls.set(alphaRoot, row)

	reg.reveal(alpha)
	pushChrome(reg, root, nil, nil, pulls, railFacts{}, emitFunc(renderer.Emit).Chrome)
	if got := pushedChrome(t, renderer).PullRequests; len(got.Items) != 1 || got.Items[0] != row {
		t.Fatalf("alpha pull requests = %+v", got)
	}

	reg.reveal(beta)
	pushChrome(reg, root, nil, nil, pulls, railFacts{}, emitFunc(renderer.Emit).Chrome)
	if got := pushedChrome(t, renderer).PullRequests; got.Items == nil || len(got.Items) != 0 || got.SignedOut {
		t.Fatalf("beta inherited alpha's pull requests: %+v", got)
	}

	reg.reveal(nil)
	pushChrome(reg, root, nil, nil, pulls, railFacts{}, emitFunc(renderer.Emit).Chrome)
	if got := pushedChrome(t, renderer).PullRequests; got.Items == nil || len(got.Items) != 0 {
		t.Fatalf("the dashboard carried pull requests: %+v", got)
	}
}

// pullWatch runs the chrome loop with alpha shown over fake pull requests, and
// returns every pushed chrome payload on a channel.
func pullWatch(t *testing.T, field time.Duration) (reg *Sessions, alpha, beta *SessionState, pulls *fakePulls, pushed chan status.Fields) {
	t.Helper()
	root := t.TempDir()
	reg = newSessions()
	alpha = reg.add(sessionDir(t, root, "alpha"), []string{"/bin/cat"}, os.Environ())
	beta = reg.add(sessionDir(t, root, "beta"), []string{"/bin/cat"}, os.Environ())
	reg.reveal(alpha)
	pulls = newFakePulls()
	pushed = make(chan status.Fields, 1)
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	go watch(ctx, reg, root, nil, emitFunc(func(event string, payload any) {
		if event != chromeName {
			return
		}
		select {
		case <-pushed:
		default:
		}
		pushed <- payload.(status.Fields)
	}).Chrome, field, time.Hour, railCounts{
		docs:  func(string) map[string]int { return map[string]int{} },
		todos: func(string) map[string]status.TodoRollup { return map[string]status.TodoRollup{} },
	}, pulls)
	return reg, alpha, beta, pulls, pushed
}

func expectRequest(t *testing.T, pulls *fakePulls) {
	t.Helper()
	select {
	case <-pulls.requested:
	case <-time.After(5 * time.Second):
		t.Fatal("no pull request refresh was requested")
	}
}

func expectNoRequest(t *testing.T, pulls *fakePulls) {
	t.Helper()
	select {
	case <-pulls.requested:
		t.Fatal("a pull request refresh was requested unprompted")
	case <-time.After(100 * time.Millisecond):
	}
}

// Catches a push that asks for a refresh: the two-second push would keep GitHub busy for ever.
func TestAFinishedRefreshDoesNotRequestAnother(t *testing.T) {
	_, alpha, _, pulls, pushed := pullWatch(t, 5*time.Millisecond)
	expectRequest(t, pulls)

	pulls.set(alpha.Root(), status.PullRequest{Repo: "acme/web", Number: 1, Title: "fresh"})
	deadline := time.After(5 * time.Second)
	for {
		select {
		case fields := <-pushed:
			if items := fields.PullRequests.Items; len(items) == 1 && items[0].Title == "fresh" {
				expectNoRequest(t, pulls)
				return
			}
		case <-deadline:
			t.Fatal("the finished refresh's rows never reached the page")
		}
	}
}

// Catches arrival asking on every wake-up, and a return from the dashboard to the same session not asking.
func TestArrivalRequestsOnceAndStaysQuietUntilTheNextSwitch(t *testing.T) {
	reg, alpha, beta, pulls, _ := pullWatch(t, time.Hour)
	expectRequest(t, pulls)
	reg.Touch()
	expectNoRequest(t, pulls)

	reg.reveal(beta)
	expectRequest(t, pulls)
	reg.Touch()
	expectNoRequest(t, pulls)

	reg.reveal(nil)
	expectNoRequest(t, pulls)
	reg.reveal(beta)
	expectRequest(t, pulls)
	reg.reveal(alpha)
	expectRequest(t, pulls)
}

// Catches a gh pr create or a repository change on the shown session waiting for the 60 s tick.
func TestACreatedMarkAndARepositoryChangeEachRequestARefresh(t *testing.T) {
	reg, alpha, beta, pulls, _ := pullWatch(t, time.Hour)
	expectRequest(t, pulls)

	reg.pullRequestsChanged(alpha.Root())
	expectRequest(t, pulls)
	reg.RepositoriesChanged(alpha.Root())
	expectRequest(t, pulls)

	reg.RepositoriesChanged(beta.Root())
	expectNoRequest(t, pulls)
}

// Catches a gh pr create behind the dashboard, or in a session not shown, waiting for the five-minute tick.
func TestACreatedMarkOnAnySessionRequestsARefreshWithTheDashboardShown(t *testing.T) {
	reg, alpha, beta, pulls, _ := pullWatch(t, time.Hour)
	expectRequest(t, pulls)

	reg.pullRequestsChanged(beta.Root())
	expectRequest(t, pulls)

	reg.reveal(nil)
	expectNoRequest(t, pulls)
	reg.pullRequestsChanged(alpha.Root())
	expectRequest(t, pulls)
	reg.pullRequestsChanged(beta.Root())
	expectRequest(t, pulls)
	reg.Touch()
	expectNoRequest(t, pulls)
}

func TestAColdSessionsTreeNamesItsManifestRunner(t *testing.T) {
	root := t.TempDir()
	dir := sessionDir(t, root, "cold")
	if err := session.WriteManifest(dir, session.Manifest{Slug: "cold", Runner: agentProviderCodex}); err != nil {
		t.Fatal(err)
	}
	tree := coldTree(nil, dir)
	if tree.Provider != agentProviderCodex || len(tree.Nodes) != 0 || tree.Coverage != "" {
		t.Fatalf("cold tree = %+v", tree)
	}
}

func TestChromePublishesDefaultAndCustomStickersAndRefreshedRows(t *testing.T) {
	root := t.TempDir()
	dir := sessionDir(t, root, "octopus")
	reg := testRegistry(t, dir)
	renderer := newFakeClient()

	pushChrome(reg, root, nil, nil, nil, railFacts{}, emitFunc(renderer.Emit).Chrome)
	got := pushedChrome(t, renderer).Stickers
	if len(got) != 4 || got[0] != (status.Sticker{ID: "star", Colour: "blue", Symbol: "star", Label: "Important"}) ||
		got[3] != (status.Sticker{ID: "exclamation", Colour: "red", Symbol: "exclamation", Label: "Has bugs"}) {
		t.Fatalf("default stickers = %#v", got)
	}
	if err := session.UpdateManifest(dir, func(m session.Manifest) (session.Manifest, error) {
		m.Sticker = "a1b2c3d4"
		return m, nil
	}); err != nil {
		t.Fatal(err)
	}
	custom := []config.Sticker{{ID: "a1b2c3d4", Colour: "pink", Symbol: "heart", Label: "Ship it"}}
	pushChrome(reg, root, &config.Config{Stickers: &custom}, nil, nil, railFacts{}, emitFunc(renderer.Emit).Chrome)
	fields := pushedChrome(t, renderer)
	if want := []status.Sticker{{ID: "a1b2c3d4", Colour: "pink", Symbol: "heart", Label: "Ship it"}}; !reflect.DeepEqual(fields.Stickers, want) {
		t.Fatalf("custom stickers = %#v", fields.Stickers)
	}
	if len(fields.Sessions) != 1 || fields.Sessions[0].Sticker != "a1b2c3d4" {
		t.Fatalf("refreshed row = %#v", fields.Sessions)
	}
}

func TestChromeReadsOneLiveConfigGenerationDuringReplacement(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	root := t.TempDir()
	first := config.StickerLabels{Star: "first", Bookmark: "first", Question: "first", Exclamation: "first"}
	second := config.StickerLabels{Star: "second", Bookmark: "second", Question: "second", Exclamation: "second"}
	cfg := &config.Config{Root: root, StickerLabels: &first}
	firstGeneration := &config.Config{Root: root, StickerLabels: &first}
	secondGeneration := &config.Config{Root: root, Welcomed: true, StickerLabels: &second}

	start := make(chan struct{})
	done := make(chan struct{})
	go func() {
		defer close(done)
		<-start
		for range 1000 {
			cfg.Replace(firstGeneration)
			cfg.Replace(secondGeneration)
		}
	}()
	close(start)
	for range 1000 {
		pushChrome(newSessions(), root, cfg, nil, nil, railFacts{}, emitFunc(func(_ string, payload any) {
			fields := payload.(status.Fields)
			switch fields.Stickers[0].Label {
			case "first":
				if !fields.Welcoming {
					t.Error("chrome mixed first labels with the second welcome state")
				}
			case "second":
				if fields.Welcoming {
					t.Error("chrome mixed second labels with the first welcome state")
				}
			default:
				t.Errorf("chrome published unknown labels: %+v", fields.Stickers)
			}
		}).Chrome)
	}
	<-done
}

type chromeClock struct {
	mu sync.Mutex
	at time.Time
}

func (c *chromeClock) now() time.Time {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.at
}

func (c *chromeClock) advance(by time.Duration) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.at = c.at.Add(by)
}

func TestAgentTreeJSONNeverCarriesANullList(t *testing.T) {
	tracker := newAgentActivity(time.Now)
	tracker.begin(agentProviderClaude, 1)
	for _, tree := range []status.AgentTree{agentTree(agentActivitySnapshot{}, "", ""), agentTree(tracker.snapshot(), "", "")} {
		body, err := json.Marshal(tree)
		if err != nil {
			t.Fatal(err)
		}
		if strings.Contains(string(body), "null") {
			t.Fatalf("tree marshals a null: %s", body)
		}
	}
}

func TestRepositoryChangeImmediatelyReplacesCachedMeasurementsWithManifestRows(t *testing.T) {
	root := t.TempDir()
	dir := sessionDir(t, root, "octopus")
	initial := session.Manifest{Slug: "octopus", Repos: []session.ManifestRepo{
		{Org: "org", Name: "docs", Role: session.RepoRoleReference, WorktreePath: "src/docs"},
	}}
	if err := session.WriteManifest(dir, initial); err != nil {
		t.Fatal(err)
	}
	reg := testRegistry(t, dir)
	select {
	case <-reg.touched:
	default:
	}
	updates := make(chan status.Fields, 8)
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()
	go watch(ctx, reg, root, nil, emitFunc(func(event string, payload any) {
		if event == chromeName {
			updates <- payload.(status.Fields)
		}
	}).Chrome, time.Hour, time.Hour, railCounts{
		docs:  func(string) map[string]int { return map[string]int{} },
		todos: func(string) map[string]status.TodoRollup { return map[string]status.TodoRollup{} },
	}, newFakePulls())

	for pushes := 0; pushes < 2; pushes++ {
		select {
		case <-updates:
		case <-time.After(5 * time.Second):
			t.Fatal("initial repository measurement did not settle")
		}
	}
	updated := initial
	updated.Repos = append([]session.ManifestRepo(nil), initial.Repos...)
	updated.Repos[0].Role = session.RepoRoleEditing
	updated.Repos = append(updated.Repos,
		session.ManifestRepo{Org: "org", Name: "svc", Role: session.RepoRoleEditing, WorktreePath: "src/svc"})
	if err := session.WriteManifest(dir, updated); err != nil {
		t.Fatal(err)
	}
	reg.RepositoriesChanged(dir)

	select {
	case fields := <-updates:
		if len(fields.Repos) != 2 || fields.Repos[0] != (status.RepoStat{Name: "org/docs", Role: "editing"}) ||
			fields.Repos[1] != (status.RepoStat{Name: "org/svc", Role: "editing"}) {
			t.Fatalf("repository change pushed %+v", fields.Repos)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("repository change did not push chrome immediately")
	}
}

func TestChromePublishesFieldsAsOneChromeEvent(t *testing.T) {
	var events []string
	chrome := newChrome(emitFunc(func(event string, _ any) {
		events = append(events, event)
	}))
	if snapshot := chrome.Snapshot(); snapshot.Activity != "" || len(snapshot.Sessions) != 0 {
		t.Fatalf("a fresh chrome is not empty: %+v", snapshot)
	}

	fields := status.EmptyFields()
	fields.Activity = "working"
	chrome.publishFields(fields)
	chrome.publishFields(fields)
	if len(events) != 1 || events[0] != chromeName {
		t.Fatalf("typed publishes = %v, want one chrome event", events)
	}
	if chrome.Snapshot().Activity != "working" {
		t.Fatalf("snapshot = %+v", chrome.Snapshot())
	}
}

// The rail row and the Overview tab read one tracker, so a terminal-timed
// session's activity reaches the page as one answer in two vocabularies.
func TestRailRowAndAgentTreeAgreeOnOneSessionsActivity(t *testing.T) {
	clock := &activityClock{at: time.Now()}
	root := t.TempDir()
	reg := newSessionsWithActivity(clock.now)
	shown := reg.add(sessionDir(t, root, "octopus"), []string{"/bin/cat"}, os.Environ())
	reg.reveal(shown)
	shown.agents.begin(agentProviderOpenCode, 1)

	for _, step := range []struct {
		name   string
		poke   func()
		rail   string
		record string
	}{
		{"output", shown.agents.output, status.ActivityWorking, agentStateWorking},
		{"attention", func() { shown.agents.attention(1, status.ActivityWaiting) }, status.ActivityWaiting, agentStateYourTurn},
		{"typing", shown.agents.input, status.ActivityWorking, agentStateWorking},
		{"silence", func() { clock.at = clock.at.Add(activityQuiet) }, status.ActivityIdle, agentStateIdle},
	} {
		step.poke()
		renderer := newFakeClient()
		pushChrome(reg, root, nil, nil, nil, railFacts{}, emitFunc(renderer.Emit).Chrome)
		fields := pushedChrome(t, renderer)
		if fields.Activity != step.rail {
			t.Fatalf("%s: chrome activity = %q, want %q", step.name, fields.Activity, step.rail)
		}
		if len(fields.Sessions) != 1 || fields.Sessions[0].Activity != step.rail {
			t.Fatalf("%s: rail rows = %+v, want activity %q", step.name, fields.Sessions, step.rail)
		}
		if got := treeRoot(t, agentTree(shown.agents.snapshot(), "", "")).State; got != step.record {
			t.Fatalf("%s: tree root reads %q while the rail reads %q", step.name, got, step.rail)
		}
	}
}

func treeRoot(t *testing.T, tree status.AgentTree) status.AgentNode {
	t.Helper()
	for _, node := range tree.Nodes {
		if node.Root {
			return node
		}
	}
	t.Fatalf("no root node in %+v", tree.Nodes)
	return status.AgentNode{}
}

// A stage mark pulses while its lead runs in the current run, and stops when
// the lead stops or the run is relaunched.
func TestChromeStagesLiveFollowsTheResearchLead(t *testing.T) {
	clock := &activityClock{at: time.Now()}
	root := t.TempDir()
	reg := newSessionsWithActivity(clock.now)
	shown := reg.add(sessionDir(t, root, "onscreen"), []string{"/bin/cat"}, os.Environ())
	reg.reveal(shown)
	live := func() status.Stages {
		renderer := newFakeClient()
		pushChrome(reg, root, nil, map[string][]status.RepoStat{}, nil, railFacts{docs: map[string]int{}}, emitFunc(renderer.Emit).Chrome)
		return pushedChrome(t, renderer).StagesLive
	}
	lead := func(hook string) workbench.AgentEventRequest {
		return workbench.AgentEventRequest{
			Provider: agentProviderClaude, Generation: 1, Hook: hook,
			AgentID: "lead-1", AgentType: "qrouton-research-lead", Timestamp: clock.now(),
		}
	}

	shown.agents.begin(agentProviderClaude, 1)
	shown.agents.apply(lead(agentevent.HookSubagentStart))
	if got := live(); got != (status.Stages{Research: true}) {
		t.Fatalf("live stages with the research lead running = %+v", got)
	}
	shown.agents.apply(lead(agentevent.HookSubagentStop))
	if got := live(); got != (status.Stages{}) {
		t.Fatalf("live stages after the lead stopped = %+v", got)
	}

	shown.agents.begin(agentProviderClaude, 2)
	start := lead(agentevent.HookSubagentStart)
	start.Generation, start.AgentID = 2, "lead-2"
	shown.agents.apply(start)
	shown.agents.begin(agentProviderClaude, 3)
	if got := live(); got != (status.Stages{}) {
		t.Fatalf("live stages after a relaunch = %+v", got)
	}
}

// A background session's row carries the stage of its live lead, and drops it
// when the lead stops.
func TestChromeRowStageFollowsABackgroundSessionsLead(t *testing.T) {
	clock := &activityClock{at: time.Now()}
	root := t.TempDir()
	reg := newSessionsWithActivity(clock.now)
	background := reg.add(sessionDir(t, root, "background"), []string{"/bin/cat"}, os.Environ())
	shown := reg.add(sessionDir(t, root, "onscreen"), []string{"/bin/cat"}, os.Environ())
	reg.reveal(shown)
	stage := func() string {
		renderer := newFakeClient()
		pushChrome(reg, root, nil, map[string][]status.RepoStat{}, nil, railFacts{docs: map[string]int{}}, emitFunc(renderer.Emit).Chrome)
		for _, r := range pushedChrome(t, renderer).Sessions {
			if r.Slug == "background" {
				return r.Summary.Stage
			}
		}
		t.Fatal("no background row")
		return ""
	}
	lead := func(hook string) workbench.AgentEventRequest {
		return workbench.AgentEventRequest{
			Provider: agentProviderClaude, Generation: 1, Hook: hook,
			AgentID: "lead-1", AgentType: "qrouton-research-lead", Timestamp: clock.now(),
		}
	}

	background.agents.begin(agentProviderClaude, 1)
	background.agents.apply(lead(agentevent.HookSubagentStart))
	if got := stage(); got != "research" {
		t.Fatalf("stage with the research lead running = %q", got)
	}
	background.agents.apply(lead(agentevent.HookSubagentStop))
	if got := stage(); got != "" {
		t.Fatalf("stage after the lead stopped = %q", got)
	}
}

func TestAgentSummaryCarriesABackgroundSessionsHeadline(t *testing.T) {
	clock := &activityClock{at: time.Now()}
	root := t.TempDir()
	reg := newSessionsWithActivity(clock.now)
	background := reg.add(sessionDir(t, root, "background"), []string{"/bin/cat"}, os.Environ())
	shown := reg.add(sessionDir(t, root, "onscreen"), []string{"/bin/cat"}, os.Environ())
	reg.reveal(shown)
	row := func() status.AgentSummary {
		renderer := newFakeClient()
		pushChrome(reg, root, nil, map[string][]status.RepoStat{}, nil, railFacts{docs: map[string]int{}}, emitFunc(renderer.Emit).Chrome)
		for _, r := range pushedChrome(t, renderer).Sessions {
			if r.Slug == "background" {
				return r.Summary
			}
		}
		t.Fatal("no background row")
		return status.AgentSummary{}
	}
	event := func(hook, tool, id, target string) workbench.AgentEventRequest {
		return workbench.AgentEventRequest{
			Provider: agentProviderClaude, Generation: 1, Hook: hook, Tool: tool, ToolUseID: id, Target: target, Timestamp: clock.now(),
		}
	}

	background.agents.begin(agentProviderClaude, 1)
	background.agents.apply(event(agentevent.HookUserPromptSubmit, "", "", ""))
	background.agents.apply(event(agentevent.HookPreToolUse, "Bash", "t1", "go test ./..."))
	if got := row(); got.State != agentStateWorking || got.Tool != "Bash" {
		t.Fatalf("working headline = %+v", got)
	}
	background.agents.apply(event(agentevent.HookPostToolUse, "Bash", "t1", "go test ./..."))
	background.agents.apply(event(agentevent.HookPreToolUse, agentevent.ToolAskUserQuestion, "ask-1", "Which branch?"))
	if got := row(); got.State != agentStateNeedsYou || got.Reason != "Which branch?" || got.Attention != status.AgentAttentionUnread {
		t.Fatalf("needs-you headline = %+v", got)
	}
}

func TestWelcomingHidesThePlacementOverlay(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	root := t.TempDir()
	reg := newSessions()
	reg.SetPlacing(true)
	var fields status.Fields
	pushChrome(reg, root, &config.Config{Root: root}, nil, nil, railFacts{}, emitFunc(func(_ string, payload any) { fields = payload.(status.Fields) }).Chrome)
	if !fields.Welcoming || fields.Placing {
		t.Fatalf("welcoming %v, placing %v", fields.Welcoming, fields.Placing)
	}
	pushChrome(reg, root, &config.Config{Root: root, Welcomed: true}, nil, nil, railFacts{}, emitFunc(func(_ string, payload any) { fields = payload.(status.Fields) }).Chrome)
	if fields.Welcoming || !fields.Placing {
		t.Fatalf("welcoming %v, placing %v", fields.Welcoming, fields.Placing)
	}
}

// Catches the rail offering a switch for a runner whose conversation qrouton
// cannot carry, or missing a named claude profile.
func TestChromeListsOnlySwitchableRunnersProfiles(t *testing.T) {
	root := t.TempDir()
	reg := testRegistry(t, sessionDir(t, root, "octopus"))
	renderer := newFakeClient()
	cfg := &config.Config{Profiles: map[string][]config.RunnerProfile{
		"claude": {{ID: "work", Label: "Work", Dir: "/w"}, {ID: "home", Label: "Home", Dir: "/h"}},
		"codex":  {{ID: "alt", Label: "Alt", Dir: "/a"}},
	}}
	pushChrome(reg, root, cfg, nil, nil, railFacts{}, emitFunc(renderer.Emit).Chrome)
	want := []status.RunnerProfiles{{Runner: "claude", Profiles: []status.Profile{{ID: "work", Label: "Work"}, {ID: "home", Label: "Home"}}}}
	if got := pushedChrome(t, renderer).Profiles; !reflect.DeepEqual(got, want) {
		t.Fatalf("profiles = %#v, want %#v", got, want)
	}
}

func writeTodo(t *testing.T, sessionRoot, name string, lines ...string) {
	t.Helper()
	path := filepath.Join(sessionRoot, "thoughts", "shared", "todos", name)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(strings.Join(lines, "\n")), 0o644); err != nil {
		t.Fatal(err)
	}
}

// Catches the shown row reading the slow roll-up, so the rail and the Overview
// disagree, or a row going stale once the user leaves the session.
func TestTheShownRowTakesItsTodosFromTheFileReadAndOthersFromTheSlowTick(t *testing.T) {
	root := t.TempDir()
	shownRoot := sessionDir(t, root, "onscreen")
	sessionDir(t, root, "background")
	writeTodo(t, shownRoot, "T1-rollout.md",
		"## Ship",
		"",
		"- [ ] Apply the migration",
		"- [ ] Announce it",
	)
	reg := testRegistry(t, shownRoot)
	background := status.TodoRollup{Open: 2, Items: []status.TodoItem{{Text: "Merge", Path: "thoughts/shared/todos/T1-x.md", Line: 3}}}
	rail := railFacts{todos: map[string]status.TodoRollup{
		"background": background,
		"onscreen":   {Open: 9, Items: []status.TodoItem{}},
	}}

	renderer := newFakeClient()
	pushChrome(reg, root, nil, nil, nil, rail, emitFunc(renderer.Emit).Chrome)
	fields := pushedChrome(t, renderer)
	rows := map[string]status.SessionRow{}
	for _, row := range fields.Sessions {
		rows[row.Slug] = row
	}
	if len(fields.Todos) != 2 {
		t.Fatalf("shown todos = %+v, want both open items", fields.Todos)
	}
	if got := rows["onscreen"].Todos; got.Open != 2 || len(got.Items) != 1 || got.Items[0].Text != "Apply the migration" {
		t.Fatalf("shown row todos = %+v, want the file's 2 open", got)
	}
	if got := rows["background"].Todos; !reflect.DeepEqual(got, background) {
		t.Fatalf("background row todos = %+v, want the slow tick's %+v", got, background)
	}
	if got := rail.todos["onscreen"]; got.Open != 2 {
		t.Fatalf("the slow roll-up still holds %+v for the shown session", got)
	}
}

// Catches the shown row's count drifting from the document menu: it must equal
// the menu's own list, even when the slow count is stale.
func TestShownSessionRowCountsTheDocumentMenuList(t *testing.T) {
	root := t.TempDir()
	shownRoot := sessionDir(t, root, "onscreen")
	for _, name := range []string{"research/R1-a.md", "plans/P1-b.md"} {
		path := filepath.Join(shownRoot, "thoughts", "shared", name)
		if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := os.WriteFile(path, []byte("x"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	reg := newSessionsWithActivity(time.Now)
	reg.reveal(reg.add(shownRoot, []string{"/bin/cat"}, os.Environ()))

	renderer := newFakeClient()
	rail := railFacts{docs: map[string]int{"onscreen": 99}}
	pushChrome(reg, root, nil, map[string][]status.RepoStat{}, nil, rail, emitFunc(renderer.Emit).Chrome)
	fields := pushedChrome(t, renderer)
	if len(fields.Documents) != 2 {
		t.Fatalf("menu lists %d documents, want 2", len(fields.Documents))
	}
	if got := fields.Sessions[0].Docs; got != len(fields.Documents) {
		t.Fatalf("shown row counts %d, menu lists %d", got, len(fields.Documents))
	}
	// Leaving the session must not roll its row back to the slow count.
	if got := rail.docs["onscreen"]; got != 2 {
		t.Fatalf("the slow count still holds %d for the shown session", got)
	}
}

type watchingViews struct {
	sessionViews
	Events
	slugs   []string
	updates map[string][]status.Fields
}

func (v *watchingViews) Interests() []string { return v.slugs }
func (v *watchingViews) WatchedChrome(slug string, fields status.Fields) {
	v.updates[slug] = append(v.updates[slug], fields)
}

func TestWatchedChromeSharesOnlyTheRailAndDropsRetiredTerminals(t *testing.T) {
	root := t.TempDir()
	reg := newSessions()
	alpha := reg.add(sessionDir(t, root, "alpha"), []string{"/bin/cat"}, nil)
	beta := reg.add(sessionDir(t, root, "beta"), []string{"/bin/cat"}, nil)
	reg.reveal(alpha)
	writeTodo(t, beta.Root(), "T1-ship.md", "- [ ] Ship")
	views := &watchingViews{Events: emitFunc(func(string, any) {}), slugs: []string{"beta", "beta", "", "missing"}, updates: map[string][]status.Fields{}}
	reg.views = views
	c := newChrome(views)
	c.bindSessions(reg, root, nil, newFakePulls())
	if got := c.SnapshotFor("beta"); got.Terminal != beta.terminal || got.Slug != "beta" || len(got.Todos) != 1 {
		t.Fatalf("first snapshot before the poll = %+v", got)
	}
	for range 2 {
		c.push(reg.watched(), nil, railFacts{}, c.publishFields)
	}
	if len(views.updates) != 3 || c.Snapshot().Slug != "alpha" {
		t.Fatalf("watched %v, primary %q", views.updates, c.Snapshot().Slug)
	}
	for _, state := range []*SessionState{alpha, beta, nil} {
		slug := state.Slug()
		updates := views.updates[slug]
		if len(updates) != 1 || updates[0].Slug != slug || !reflect.DeepEqual(updates[0].Sessions, c.Snapshot().Sessions) {
			t.Fatalf("events for %q = %+v", slug, updates)
		}
		if state == beta {
			if updates[0].Terminal != beta.terminal || len(updates[0].Todos) != 1 {
				t.Fatalf("missing beta details: %+v", updates[0])
			}
		} else if updates[0].Terminal == beta.terminal || len(updates[0].Todos) != 0 {
			t.Fatalf("beta leaked to %q", slug)
		}
	}
	reg.forget(beta)
	if got := c.SnapshotFor("beta"); got.Terminal != "" || got.Slug != "" {
		t.Fatalf("retired snapshot = %+v", got)
	}
	second := reg.add(beta.Root(), []string{"/bin/cat"}, nil)
	if got := c.SnapshotFor("beta"); got.Terminal != second.terminal {
		t.Fatalf("reopened terminal = %q, want %q", got.Terminal, second.terminal)
	}
}

type leavingPulls struct {
	*fakePulls
	during func()
}

func (l leavingPulls) rows(root string) status.PullRequestList {
	l.during()
	return l.fakePulls.rows(root)
}

// Catches chrome built for a session every client left, or one that unloaded,
// while the build ran.
func TestChromeChecksItsSessionAgainAfterBuilding(t *testing.T) {
	root := t.TempDir()
	reg := newSessions()
	reg.reveal(reg.add(sessionDir(t, root, "alpha"), []string{"/bin/cat"}, nil))
	beta := reg.add(sessionDir(t, root, "beta"), []string{"/bin/cat"}, nil)
	views := &watchingViews{Events: emitFunc(func(string, any) {}), slugs: []string{"beta"}, updates: map[string][]status.Fields{}}
	reg.views = views
	c := newChrome(views)
	during := func() { views.slugs = nil }
	c.bindSessions(reg, root, nil, leavingPulls{newFakePulls(), func() { during() }})
	c.push(reg.watched(), nil, railFacts{}, c.publishFields)
	if len(views.updates["beta"]) != 0 || len(views.updates["alpha"]) != 1 {
		t.Fatalf("published %v after every client left beta", views.updates)
	}
	c.cache = nil
	during = func() { reg.forget(beta) }
	if got := c.SnapshotFor("beta"); got.Slug != "" || got.Terminal != "" {
		t.Fatalf("a session unloaded while its snapshot was built came back as %+v", got)
	}
}
