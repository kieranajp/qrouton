package core

import (
	"context"
	"maps"
	"reflect"
	"slices"
	"sync"
	"time"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/status"
)

// Chrome is what every window draws around the terminals. It keeps the latest,
// for a window that subscribes after it was sent.
type Chrome struct {
	reg         *Sessions
	root        string
	cfg         *config.Config
	pulls       pullRequestSource
	cache       map[*SessionState]status.Fields
	mu          sync.RWMutex
	fields      status.Fields
	initialized bool
	events      Events
	tree        func(slug string) status.AgentTree
}

func newChrome(events Events) *Chrome {
	return &Chrome{fields: status.EmptyFields(), events: events}
}

func (c *Chrome) Snapshot() status.Fields {
	c.mu.RLock()
	defer c.mu.RUnlock()
	return c.fields
}

func (c *Chrome) publishFields(fields status.Fields) {
	c.mu.Lock()
	if c.initialized && reflect.DeepEqual(c.fields, fields) {
		c.mu.Unlock()
		return
	}
	c.fields = fields
	c.initialized = true
	c.mu.Unlock()
	c.events.Chrome(fields)
}

type watchedChrome interface {
	WatchedChrome(slug string, fields status.Fields)
}

func (c *Chrome) bindSessions(reg *Sessions, root string, cfg *config.Config, pulls pullRequestSource) {
	c.reg, c.root, c.cfg, c.pulls = reg, root, cfg, pulls
}

// SnapshotFor may be the first reader of a newly watched session, before
// the poll has published it. Repository measurements can follow on the stream.
func (c *Chrome) SnapshotFor(slug string) status.Fields {
	state := c.reg.BySlug(slug)
	if state == nil && slug != "" {
		return status.EmptyFields()
	}
	c.mu.RLock()
	fields, ok := c.cache[state]
	c.mu.RUnlock()
	if !ok {
		rail := railFacts{docs: map[string]int{}, todos: map[string]status.TodoRollup{}}
		for _, row := range c.Snapshot().Sessions {
			rail.docs[row.Slug], rail.todos[row.Slug] = row.Docs, row.Todos
		}
		fields = c.views([]*SessionState{state}, nil, rail)[state]
	}
	if c.reg.BySlug(slug) != state {
		return status.EmptyFields()
	}
	return fields
}

func (c *Chrome) watch(ctx context.Context) {
	c.poll(ctx, chromeInterval, repoStatInterval,
		railCounts{docs: status.DocumentCounts, todos: status.Todos}, c.publishFields)
}

// railCounts is what the rail counts per session. Every session's documents and
// open todos ride the slow ticker.
type railCounts struct {
	docs  func(root string) map[string]int
	todos func(root string) map[string]status.TodoRollup
}

// railFacts are the per-session counts a push copies onto the rail's rows.
type railFacts struct {
	docs  map[string]int
	todos map[string]status.TodoRollup
}

// pullRequestSource is the Dashboard as the chrome loop sees it.
type pullRequestSource interface {
	rows(root string) status.PullRequestList
	Request()
}

// measurement is one session's repository stats, named by the session they were
// measured for: a switch must not inherit the last session's numbers.
type measurement struct {
	owner *SessionState
	stats []status.RepoStat
}

// poll takes its intervals, its rail counts and its pull requests so a test
// can drive the tickers apart. Everything a background session costs rides the
// slow one.
func (c *Chrome) poll(ctx context.Context, field, slow time.Duration, count railCounts, publish func(status.Fields)) {
	reg, root, pulls := c.reg, c.root, c.pulls
	fields := time.NewTicker(field)
	defer fields.Stop()
	stats := time.NewTicker(slow)
	defer stats.Stop()

	measured := map[string][]status.RepoStat{}
	rail := railFacts{docs: count.docs(root), todos: count.todos(root)}
	result := make(chan measurement, 1)
	// Only one git measurement runs at a time. A slow worktree must not delay the rail.
	var pending *SessionState
	requested := map[string]bool{}
	for {
		watched := reg.watched()
		watching := make(map[string]bool, len(watched))
		request := false
		for _, state := range watched {
			if state == nil {
				continue
			}
			dir := state.Root()
			watching[dir] = true
			if !requested[dir] {
				request = true
			}
			if _, done := measured[dir]; !done && pending == nil {
				pending = state
				go func() { result <- measurement{owner: state, stats: status.Repos(ctx, dir)} }()
			}
			if reg.trees != nil {
				reg.trees.schedule(state)
			}
		}
		if request {
			pulls.Request()
		}
		requested = watching
		c.push(watched, measured, rail, publish)
		select {
		case <-ctx.Done():
			return
		case done := <-result:
			if pending == done.owner && reg.BySlug(done.owner.Slug()) == done.owner {
				measured[done.owner.Root()] = done.stats
			}
			pending = nil
		case <-stats.C:
			clear(measured)
			rail.docs = count.docs(root)
			rail.todos = count.todos(root)
		case <-reg.touched:
			for _, dir := range reg.takeRepositoryChanges() {
				delete(measured, dir)
				delete(requested, dir)
			}
			if len(reg.takePullRequestChanges()) > 0 {
				pulls.Request()
			}
		case <-fields.C:
		}
	}
}

// A rail is shared by every view. Measure the watched rows before publishing
// any of them so the dashboard and the session agree even between slow ticks.
func (c *Chrome) views(watched []*SessionState, measured map[string][]status.RepoStat, rail railFacts) map[*SessionState]status.Fields {
	reg := c.reg
	for _, state := range reg.all() {
		state.mu.Lock()
		state.pruneBugReports(reg.now())
		state.mu.Unlock()
	}
	configSnapshot := c.cfg.Snapshot()
	profiles := switchableProfiles(configSnapshot)
	stickers := []status.Sticker{}
	for _, s := range configSnapshot.EffectiveStickers() {
		stickers = append(stickers, status.Sticker{ID: s.ID, Colour: s.Colour, Symbol: s.Symbol, Label: s.Label})
	}
	snapshots := reg.agentActivitySnapshots()
	rows := reg.railOrder(status.Sessions(c.root))
	if rail.docs == nil {
		rail.docs = map[string]int{}
	}
	if rail.todos == nil {
		rail.todos = map[string]status.TodoRollup{}
	}
	next := make(map[*SessionState]status.Fields, len(watched))
	for _, state := range watched {
		fields := sessionFields(state, measured, c.pulls)
		fields.Stickers, fields.Profiles = stickers, profiles
		fields.Welcoming = configSnapshot != nil && !configSnapshot.Welcomed && fields.Slug == "" && len(rows) == 0
		fields.Placing = reg.Placing() && !fields.Welcoming
		if snapshot, ok := snapshots[fields.Slug]; ok {
			fields.StagesLive = status.StagesFor(snapshot.LiveTypes)
		}
		if fields.Slug != "" {
			rail.docs[fields.Slug] = len(fields.Documents)
			rail.todos[fields.Slug] = status.Rollup(fields.Todos)
		}
		fields.Sessions = rows
		next[state] = fields
	}
	for i, row := range rows {
		if state := reg.BySlug(row.Slug); state != nil {
			if state.alive() {
				rows[i].Terminal = state.terminal
			}
			rows[i].Activity = state.agents.state()
		}
		if snapshot, ok := snapshots[row.Slug]; ok {
			rows[i].Summary = agentSummary(snapshot)
		}
		rows[i].Docs = rail.docs[row.Slug]
		if rollup, ok := rail.todos[row.Slug]; ok {
			rows[i].Todos = rollup
		}
	}
	return next
}

func (c *Chrome) push(watched []*SessionState, measured map[string][]status.RepoStat, rail railFacts, publish func(status.Fields)) {
	next := c.views(watched, measured, rail)
	c.mu.Lock()
	last := c.cache
	c.cache = next
	c.mu.Unlock()
	live := c.reg.watched()
	if watched[0] == live[0] {
		publish(next[watched[0]])
	}
	clients, ok := c.events.(watchedChrome)
	if !ok {
		return
	}
	for state, fields := range next {
		if !slices.Contains(live, state) {
			continue
		}
		if previous, ok := last[state]; !ok || !reflect.DeepEqual(previous, fields) {
			clients.WatchedChrome(state.Slug(), fields)
		}
	}
}

func sessionFields(shown *SessionState, measured map[string][]status.RepoStat, pulls pullRequestSource) status.Fields {
	shownRoot := shown.Root()
	fields := status.EmptyFields()
	if shown != nil {
		fields = shown.statusReader.Read(shownRoot)
		shown.mu.Lock()
		if report := shown.bugReports[shown.latestBugReport]; report != nil {
			fields.BugReportID, fields.BugReportStatus, fields.BugReportLabel = report.outcome.ID, report.outcome.Status, bugReportReviewLabel
		}
		shown.mu.Unlock()
		fields.Activity = shown.agents.state()
		if pending := shown.PendingPicker(); pending != nil {
			fields.Picker, fields.PickerID = true, pending.ID
		}
		fields.Guided = shown.switchShown()
		if shown.alive() {
			fields.Terminal = shown.terminal
		}
	}
	if repos, ok := measured[shownRoot]; ok {
		fields.Repos = repos
	}
	if pulls != nil && shownRoot != "" {
		fields.PullRequests = pulls.rows(shownRoot)
	}
	return fields
}

func switchableProfiles(cfg *config.Config) []status.RunnerProfiles {
	out := []status.RunnerProfiles{}
	if cfg == nil {
		return out
	}
	for _, runner := range slices.Sorted(maps.Keys(cfg.Profiles)) {
		if !launch.SwitchesProfiles(runner) {
			continue
		}
		group := status.RunnerProfiles{Runner: runner, Profiles: []status.Profile{}}
		for _, p := range cfg.Profiles[runner] {
			group.Profiles = append(group.Profiles, status.Profile{ID: p.ID, Label: p.Label})
		}
		out = append(out, group)
	}
	return out
}

func agentSummary(snapshot agentActivitySnapshot) status.AgentSummary {
	summary := status.AgentSummary{
		Attention: status.AgentAttentionNone,
		Active:    snapshot.Active,
		Coverage:  status.AgentCoverageNone,
		Running:   snapshot.Running,
	}
	if !snapshot.Running {
		return summary
	}
	summary.Stage = status.StagesFor(snapshot.LiveTypes).Latest()
	for _, record := range snapshot.Records {
		if record.Root && record.Generation == snapshot.Generation {
			summary.State, summary.Reason = record.State, record.Reason
			summary.Tool = record.Tool
			break
		}
	}
	if snapshot.Capabilities.Children {
		summary.Coverage = status.AgentCoverageFull
	} else {
		summary.Coverage = status.AgentCoverageRoot
	}
	if snapshot.Capabilities.Attention {
		if snapshot.Unread {
			summary.Attention = status.AgentAttentionUnread
		}
	} else {
		summary.Attention = status.AgentAttentionUnknown
	}
	return summary
}
