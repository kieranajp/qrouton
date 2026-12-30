package core

import (
	"fmt"
	"path/filepath"
	"reflect"
	"slices"
	"sync"
	"time"

	"github.com/kieranajp/qrouton/internal/codex"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/status"
)

// AgentTree answers the Overview tab on load; the AgentTree event only fires on a
// change after that.
func (c *Chrome) AgentTree(slug string) status.AgentTree {
	c.mu.RLock()
	tree := c.tree
	c.mu.RUnlock()
	if tree == nil {
		return agentTree(agentActivitySnapshot{}, "", "")
	}
	return tree(slug)
}

func (c *Chrome) answerTrees(tree func(slug string) status.AgentTree) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.tree = tree
}

// agentTree is what the Overview draws. fallback names the runner a session
// with no announced run was assembled with, and root is the session's
// directory, which a written file must be inside to count as its document.
func agentTree(snapshot agentActivitySnapshot, fallback, root string) status.AgentTree {
	provider := snapshot.Provider
	caps := snapshot.Capabilities
	if provider == "" {
		provider, caps = fallback, capabilitiesFor(fallback)
	}
	tree := status.AgentTree{
		Provider: provider, ProviderLabel: launch.RunnerLabel(provider),
		Coverage: coverageNote(provider, caps), Tools: caps.Tools,
		Nodes: []status.AgentNode{},
	}
	for _, record := range snapshot.Records {
		node := status.AgentNode{
			ID: record.ID, Run: record.RunID, Parent: record.ParentID, Root: record.Root,
			Placed: record.ParentKnown, Type: record.Type, Stage: status.StageOf(record.Type),
			Description: record.Description, TaskName: record.TaskName,
			State: record.State, Reason: record.Reason, Tool: record.Tool, Target: record.Target,
			Started: record.StartedAt, Finished: record.FinishedAt,
			ToolCount: record.ToolCount, Tokens: record.Tokens, LastMessage: record.LastMessage,
			Files: append([]string{}, record.Files...), Documents: writtenDocuments(root, record.Files),
			Tools: make([]status.AgentToolEvent, 0, len(record.Tools)),
		}
		if node.Root {
			node.Parent = ""
		}
		for _, call := range record.Tools {
			node.Tools = append(node.Tools, status.AgentToolEvent{
				Tool: call.Tool, Target: call.Target, Start: call.Start, End: call.End, Failed: call.Failed,
				Abandoned: call.Abandoned,
			})
		}
		tree.Nodes = append(tree.Nodes, node)
	}
	return tree
}

// profileLabel answers the raw id for a profile config no longer has, so the
// pane still says which account the session is pinned to.
func profileLabel(cfg *config.Config, runner, id string) string {
	if id == "" {
		return ""
	}
	if cfg != nil {
		if profile, ok := cfg.Profile(runner, id); ok {
			return profile.Label
		}
	}
	return id
}

func writtenDocuments(root string, files []string) []status.Document {
	documents := []status.Document{}
	if root == "" {
		return documents
	}
	for _, file := range files {
		rel, inside := sessionpaths.Within(root, file)
		if !inside {
			continue
		}
		if id := status.ArtifactID(rel); id != "" {
			documents = append(documents, status.Document{
				Name: filepath.Base(rel), Path: rel, Kind: status.DocumentKind(rel), ID: id,
			})
		}
	}
	return documents
}

func coverageNote(provider string, caps agentCapabilities) string {
	label := launch.RunnerLabel(provider)
	switch {
	case provider == "" || provider == codex.Binary || caps.Parents:
		return ""
	case !caps.Children:
		return fmt.Sprintf(agentCoverageRootOnly, label)
	case caps.Tools:
		return fmt.Sprintf(agentCoverageOwnTools, label)
	default:
		return fmt.Sprintf(agentCoverageNoTools, label)
	}
}

// agentTrees pushes each watched session's tree, at most once per interval and
// never twice the same. A timer flushes it, so the last change before a quiet
// spell still draws.
type agentTrees struct {
	events   Events
	interval time.Duration
	watched  func() []*SessionState
	build    func(*SessionState) status.AgentTree
	after    func(time.Duration, func())

	mu      sync.Mutex
	pending map[*SessionState]bool
	last    map[string]publishedTree
}

// Reloading a slug clears its published tree, even if the new tree is identical.
type publishedTree struct {
	terminal string
	tree     status.AgentTree
}

func newAgentTrees(events Events, interval time.Duration, watched func() []*SessionState, build func(*SessionState) status.AgentTree) *agentTrees {
	return &agentTrees{
		events: events, interval: interval, watched: watched, build: build,
		after:   func(d time.Duration, f func()) { time.AfterFunc(d, f) },
		pending: map[*SessionState]bool{}, last: map[string]publishedTree{},
	}
}

func (t *agentTrees) schedule(state *SessionState) {
	if state == nil {
		return
	}
	t.mu.Lock()
	defer t.mu.Unlock()
	if t.pending[state] {
		return
	}
	t.pending[state] = true
	t.after(t.interval, func() { t.flush(state) })
}

func (t *agentTrees) flush(state *SessionState) {
	t.mu.Lock()
	delete(t.pending, state)
	t.mu.Unlock()
	if !slices.Contains(t.watched(), state) {
		return
	}
	tree := t.build(state)
	if !slices.Contains(t.watched(), state) {
		return
	}
	slug := state.Slug()
	t.mu.Lock()
	if previous, ok := t.last[slug]; ok && previous.terminal == state.terminal && reflect.DeepEqual(previous.tree, tree) {
		t.mu.Unlock()
		return
	}
	t.last[slug] = publishedTree{terminal: state.terminal, tree: tree}
	t.mu.Unlock()
	t.events.AgentTree(slug, tree)
}
