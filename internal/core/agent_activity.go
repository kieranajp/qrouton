package core

import (
	"slices"
	"sort"
	"strconv"
	"sync"
	"time"

	"github.com/kieranajp/qrouton/internal/agentevent"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
)

type agentCapabilities struct {
	Attention bool
	Children  bool
	// Tools is every agent's calls as they happen, which alone places nobody.
	Tools    bool
	Parents  bool
	Outcomes bool
}

type agentRecord struct {
	ID          string
	RunID       string
	Provider    string
	ParentID    string
	Type        string
	TaskName    string
	Description string
	State       string
	ParentKnown bool
	Root        bool
	Generation  uint64
	StartedAt   time.Time
	FinishedAt  time.Time

	// spawn is the tool_use_id of the Agent call this record is placed by, and
	// confirmed means that call's own result named it.
	spawn     string
	confirmed bool

	Outcome     string
	Tokens      int
	DurationMs  int64
	LastMessage string
	Tools       []agentToolCall
	Files       []string

	// Reason, Tool and Target are filled when a snapshot derives the state.
	// A failed record keeps its reason.
	Reason string
	Tool   string
	Target string

	// resumedAfter is when the activation this agent resumed from finished.
	resumedAfter time.Time
	// held is a stop that came while the agent's own children still ran: it
	// waits on them until it acts again or stops with none left.
	held   bool
	heldAt time.Time

	// needs is the root's: why the session waits on the user, which agent
	// asked, and the ask call whose result clears it.
	needs     string
	needsTool string
	needsFrom string
	needsAt   time.Time
	// turnEnded and background are the root's: its turn is over, and these
	// background agents have not reported their outcome yet. Hooks race, so
	// a stop or prompt older than the latest of the other is stale.
	turnEnded bool
	// interrupted is a turn the user stopped, so what it was writing may be half done.
	interrupted bool
	// quiet is a turn nothing said was over, whose terminal then fell silent.
	quiet      bool
	background map[string]bool
	promptAt   time.Time
	stopAt     time.Time
}

type agentToolCall struct {
	ID     string
	Tool   string
	Target string
	Closed bool
}

type agentActivitySnapshot struct {
	Provider     string
	Generation   uint64
	Running      bool
	Unread       bool
	Active       int
	Capabilities agentCapabilities
	Records      []agentRecord
	// LiveTypes are the types of the current run's agents still running.
	LiveTypes []string
}

type agentRecordKey struct {
	provider string
	runID    string
	id       string
	root     bool
}

type agentActivity struct {
	mu  sync.Mutex
	now func() time.Time

	provider   string
	generation uint64
	setupRuns  uint64
	// lastRun is the run whose tree is kept until the next one starts.
	lastRun string
	running bool
	waiting bool
	unread  bool
	rung    bool
	spoke   time.Time
	records map[agentRecordKey]*agentRecord
	run     *agentRun

	// heardAt is the last event from a runner that promises none, and zero
	// until this run's first.
	heardAt time.Time
}

func newAgentActivity(now func() time.Time) *agentActivity {
	return &agentActivity{
		now:     now,
		records: map[agentRecordKey]*agentRecord{},
		run:     newAgentRun(),
	}
}

func (a *agentActivity) begin(provider string, generation uint64) bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	if generation == a.generation && a.generation != 0 {
		return false
	}
	now := a.now()
	a.finishActiveLocked(now, agentStateEnded)
	a.keepOnlyLocked(a.lastRun)
	a.provider = provider
	a.generation = generation
	a.run = newAgentRun()
	a.running = true
	a.waiting = false
	a.unread = false
	a.rung = false
	a.spoke = time.Time{}
	a.heardAt = time.Time{}
	runID := strconv.FormatUint(generation, 10)
	a.lastRun = runID
	a.records[a.keyLocked(agentRootID, true)] = &agentRecord{
		ID: agentRootID, RunID: runID, Provider: provider,
		State: agentLive, Root: true, ParentKnown: true,
		Generation: generation, StartedAt: now, turnEnded: true,
	}
	return true
}

// lifecycle is a runner that reports only its children starting and stopping.
// A child hangs off the agent its parent names when that agent is known, and
// off the root otherwise.
func (a *agentActivity) lifecycle(event workbench.DelegatedLifecycleRequest) bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	if !a.currentLocked(event.Provider, event.Generation) || event.ID == "" {
		return false
	}
	now := a.now()
	key := a.keyLocked(event.ID, false)
	record := a.records[key]
	parentID := agentRootID
	if event.ParentID != "" && a.records[a.keyLocked(event.ParentID, false)] != nil {
		parentID = event.ParentID
	}
	switch event.Kind {
	case workbench.LifecycleStart:
		if record != nil {
			return false
		}
		started := event.Timestamp
		if started.IsZero() {
			started = now
		}
		a.records[key] = &agentRecord{
			ID: event.ID, RunID: a.lastRun, Provider: event.Provider,
			ParentID: parentID, Type: event.Type, TaskName: event.TaskName, State: agentLive, ParentKnown: true,
			Generation: event.Generation, StartedAt: started,
		}
	case workbench.LifecycleStop:
		if record == nil {
			a.records[key] = &agentRecord{
				ID: event.ID, RunID: a.lastRun, Provider: event.Provider,
				ParentID: parentID, Type: event.Type, State: agentStateDone, ParentKnown: true,
				Generation: event.Generation, FinishedAt: now,
			}
			break
		}
		if record.State != agentLive {
			return false
		}
		record.State = agentStateDone
		record.FinishedAt = now
	default:
		return false
	}
	a.capLocked()
	return true
}

// whileCurrent runs fn only for the runner generation now announced, and holds
// off the next announcement until fn returns.
func (a *agentActivity) whileCurrent(provider string, generation uint64, fn func()) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.currentLocked(provider, generation) {
		fn()
	}
}

func (a *agentActivity) currentLocked(provider string, generation uint64) bool {
	return a.running && generation == a.generation && provider == a.provider
}

func (a *agentActivity) keyLocked(id string, root bool) agentRecordKey {
	return agentRecordKey{provider: a.provider, runID: a.lastRun, id: id, root: root}
}

// attention is a lifecycle-only runner's own word on its root. Waiting and a
// turn ending with nothing delegated still running ask for the chime.
func (a *agentActivity) attention(generation uint64, state string) (changed, alert bool) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if !a.running || generation != a.generation {
		return false, false
	}
	switch state {
	case status.ActivityWaiting:
		a.waiting = true
		a.unread = true
		return true, true
	case status.ActivityWorking:
		a.waiting = false
		a.spoke = a.now()
		return true, false
	case status.ActivityTurnEnded:
		if a.delegatingLocked() {
			return false, false
		}
		a.waiting = true
		a.unread = true
		return true, true
	}
	return false, false
}

// ring claims the one chime a session gets between two things the user types,
// whichever of its runner's hooks or tools asks for it first.
func (a *agentActivity) ring() bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	if a.rung {
		return false
	}
	a.rung = true
	return true
}

func (a *agentActivity) delegatingLocked() bool {
	for _, record := range a.records {
		if !record.Root && record.Generation == a.generation && record.State == agentLive {
			return true
		}
	}
	return false
}

// output and input are the conversation PTY's own timing, which the workbench
// reads whether or not a runner has announced a generation to attribute it to.
func (a *agentActivity) output() {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.settleLocked(a.now())
	a.spoke = a.now()
}

func (a *agentActivity) input() {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.settleLocked(a.now())
	// Moving through agy's question is not an answer, which its own event brings.
	if root := a.rootLocked(); root != nil && (a.heardAt.IsZero() || root.needsTool == "") {
		root.needs, root.needsTool, root.needsFrom = "", "", ""
	}
	a.waiting = false
	a.unread = false
	a.rung = false
	a.spoke = a.now()
}

func (a *agentActivity) seen() {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.unread = false
}

// state is what the rail says about this session. A runner that reports its
// tool calls is read from its events; any other from its own waiting hook and
// the PTY's timing, never its contents.
func (a *agentActivity) state() string {
	a.mu.Lock()
	defer a.mu.Unlock()
	now := a.now()
	a.settleLocked(now)
	root := a.rootLocked()
	if !a.toolsLocked() || root == nil || root.State != agentLive {
		return a.stateLocked(now)
	}
	switch state, _, _, _ := a.displayLocked(root, now); state {
	case agentStateNeedsYou, agentStateYourTurn:
		return status.ActivityWaiting
	case agentStateWorking, agentStateWaitingAgents:
		return status.ActivityWorking
	}
	return status.ActivityIdle
}

// free is why nothing should be typed to the agent now, or the run a line would reach.
func (a *agentActivity) free() (generation uint64, err error) {
	a.mu.Lock()
	defer a.mu.Unlock()
	now := a.now()
	a.settleLocked(now)
	root := a.rootLocked()
	if !a.running || root == nil || root.State != agentLive {
		return 0, ErrAgentStopped
	}
	state, _, _, _ := a.displayLocked(root, now)
	switch {
	case state == agentStateNeedsYou:
		return 0, ErrAgentNeedsYou
	case state == agentStateWorking:
		return 0, ErrAgentWorking
	case state == agentStateWaitingAgents, !a.toolsLocked() && a.delegatingLocked():
		return 0, ErrAgentDelegating
	}
	return a.generation, nil
}

func (a *agentActivity) runs(generation uint64) bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.running && a.generation == generation
}

// turnEndedSince is whether the agent has finished a turn since then and is back
// at its prompt. reports is false for an agent that never says.
func (a *agentActivity) turnEndedSince(since time.Time) (ended, reports bool) {
	a.mu.Lock()
	defer a.mu.Unlock()
	root := a.rootLocked()
	if root == nil || !a.toolsLocked() {
		return false, false
	}
	state, _, _, _ := a.displayLocked(root, a.now())
	return state == agentStateYourTurn && !root.interrupted && root.stopAt.After(since), true
}

// inTurnSince is whether the turn that was running then has neither ended, been
// interrupted nor been followed by another prompt.
func (a *agentActivity) inTurnSince(then time.Time) bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	root := a.rootLocked()
	return root != nil && !root.promptAt.After(then) && !root.stopAt.After(then)
}

// settleLocked ends a turn no event will: agy sends nothing when the user
// presses Escape, but it redraws its terminal for as long as it works.
func (a *agentActivity) settleLocked(now time.Time) {
	root := a.rootLocked()
	if a.heardAt.IsZero() || root == nil || root.State != agentLive || now.Sub(a.spoke) < activityQuiet || now.Sub(a.heardAt) < activityQuiet {
		return
	}
	if state, _, _, _ := a.displayLocked(root, now); state == agentStateWorking {
		root.quiet = true
	}
}

func (a *agentActivity) stateLocked(now time.Time) string {
	switch {
	case a.waiting:
		return status.ActivityWaiting
	case !a.spoke.IsZero() && now.Sub(a.spoke) < activityQuiet:
		return status.ActivityWorking
	default:
		return status.ActivityIdle
	}
}

func (a *agentActivity) exitWithProvider(provider string, code int) bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	now := a.now()
	rootState := agentStateDone
	if code != 0 {
		rootState = agentStateFailed
	}
	if !a.running {
		if provider == "" {
			return false
		}
		a.setupRuns++
		runID := agentSetupRunPrefix + strconv.FormatUint(a.setupRuns, 10)
		a.keepOnlyLocked(a.lastRun)
		a.lastRun = runID
		a.provider = provider
		a.waiting = false
		a.spoke = time.Time{}
		key := agentRecordKey{provider: provider, runID: runID, id: agentRootID, root: true}
		a.records[key] = &agentRecord{
			ID: agentRootID, RunID: runID, Provider: provider, ParentKnown: true,
			State: rootState, Root: true, StartedAt: now, FinishedAt: now,
		}
		return true
	}
	if root := a.records[a.keyLocked(agentRootID, true)]; root != nil {
		root.State = rootState
		root.FinishedAt = now
	}
	a.finishActiveLocked(now, agentStateEnded)
	a.spoke = time.Time{}
	return true
}

func (a *agentActivity) snapshot() agentActivitySnapshot {
	a.mu.Lock()
	defer a.mu.Unlock()
	now := a.now()
	a.settleLocked(now)
	records := make([]agentRecord, 0, len(a.records))
	active := 0
	var live []string
	for _, record := range a.records {
		if record.State == agentLive {
			active++
			if a.running && !record.Root && record.Generation == a.generation && record.Type != "" {
				live = append(live, record.Type)
			}
		}
		copy := *record
		copy.Tools = slices.Clone(record.Tools)
		copy.Files = slices.Clone(record.Files)
		copy.background = nil
		copy.State, copy.Reason, copy.Tool, copy.Target = a.displayLocked(record, now)
		records = append(records, copy)
	}
	sort.Slice(records, func(i, j int) bool {
		iCurrent := a.generation != 0 && records[i].Generation == a.generation
		jCurrent := a.generation != 0 && records[j].Generation == a.generation
		if iCurrent != jCurrent {
			return iCurrent
		}
		if records[i].Generation != records[j].Generation {
			return records[i].StartedAt.After(records[j].StartedAt)
		}
		if records[i].Root != records[j].Root {
			return records[i].Root
		}
		if !records[i].StartedAt.Equal(records[j].StartedAt) {
			return records[i].StartedAt.After(records[j].StartedAt)
		}
		if records[i].RunID != records[j].RunID {
			return records[i].RunID < records[j].RunID
		}
		return records[i].ID < records[j].ID
	})
	return agentActivitySnapshot{
		Provider: a.provider, Generation: a.generation, Running: a.running, Unread: a.running && a.unread,
		Active: active, Capabilities: a.capabilitiesLocked(), Records: records,
		LiveTypes: live,
	}
}

// finishActiveLocked closes the run: whatever had not stopped by then ended
// with it rather than finishing.
func (a *agentActivity) finishActiveLocked(now time.Time, state string) {
	for _, record := range a.records {
		if record.State != agentLive {
			continue
		}
		record.State = state
		record.FinishedAt = now
	}
	a.running = false
	a.waiting = false
}

// keepOnlyLocked drops every run but one, which is how the previous run's tree
// stays on screen until the next relaunch.
func (a *agentActivity) keepOnlyLocked(runID string) {
	for key := range a.records {
		if key.runID != runID {
			delete(a.records, key)
		}
	}
}

// capLocked drops the oldest finished leaves once the tree outgrows its cap. A
// live agent or one with children is never dropped.
func (a *agentActivity) capLocked() {
	if len(a.records) <= agentRecordCap {
		return
	}
	type runAgent struct{ run, id string }
	parents := map[runAgent]bool{}
	for key, record := range a.records {
		parents[runAgent{key.runID, record.ParentID}] = true
	}
	var leaves []agentRecordKey
	for key, record := range a.records {
		if record.Root || record.State == agentLive || parents[runAgent{key.runID, record.ID}] {
			continue
		}
		leaves = append(leaves, key)
	}
	sort.Slice(leaves, func(i, j int) bool {
		return a.records[leaves[i]].FinishedAt.Before(a.records[leaves[j]].FinishedAt)
	})
	for _, key := range leaves {
		if len(a.records) <= agentRecordCap {
			return
		}
		delete(a.records, key)
	}
}

func agentStateFor(activity string) string {
	switch activity {
	case status.ActivityWaiting:
		return agentStateYourTurn
	case status.ActivityWorking:
		return agentStateWorking
	default:
		return agentStateIdle
	}
}

// capabilitiesFor is what a runner can be relied on to report. agy's hooks need
// a release that has them, so it promises nothing until a run is heard from.
func capabilitiesFor(provider string) agentCapabilities {
	hooks := launch.RunnerHooks(provider)
	if slices.Contains(hooks, agentevent.HookPreInvocation) {
		return agentCapabilities{}
	}
	tools := slices.Contains(hooks, agentevent.HookPostToolUse)
	return agentCapabilities{
		Attention: slices.Contains(hooks, agentevent.HookNotification),
		Children:  slices.Contains(hooks, agentevent.HookSubagentStart),
		Tools:     tools,
		Parents:   tools,
		Outcomes:  tools,
	}
}

func (a *agentActivity) capabilitiesLocked() agentCapabilities {
	if !a.heardAt.IsZero() {
		return agentCapabilities{Attention: true, Children: true, Tools: true}
	}
	return capabilitiesFor(a.provider)
}
