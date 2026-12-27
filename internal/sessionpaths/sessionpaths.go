// Package sessionpaths owns the on-disk layout of a qrouton session: the
// manifest, the session-private directory, and everything qrouton generates
// inside it. Several packages write into that directory, and a path convention
// with several authors is a path convention that drifts.
package sessionpaths

import (
	"path/filepath"
	"strings"
)

const (
	// DirName holds session-private state, including the editable brief.
	DirName = ".qrouton"

	// ManifestName identifies a session directory. It is written last during
	// assembly, so a directory without it must not appear resumable.
	ManifestName = "qrouton.json"

	// SrcDirName holds the repository worktrees.
	SrcDirName = "src"

	// ThoughtsDirName holds durable workflow artifacts, shared with the user.
	ThoughtsDirName = "thoughts"
	SharedDirName   = "shared"

	// canonicalPromptsDirName holds the stamped prompt assets that the runner
	// discovery files link to.
	canonicalPromptsDirName = "prompts"

	// agyHomeDirName holds the configuration root an agy session is pointed at.
	agyHomeDirName = "agy"

	manifestLockName    = "manifest.lock"
	notifyScriptName    = "notify.sh"
	workbenchLogName    = "workbench.log"
	agentLogName        = "agent.log"
	briefName           = "brief.md"
	handoffName         = "handoff.md"
	handoffPendingName  = "handoff.pending"
	initialPromptName   = "initial-prompt"
	agentNoticeName     = "agent-notice"
	agentNoticeLockName = "agent-notice.lock"
	agentPIDName        = "agent.pid"
	openedName          = "opened"
	conversationName    = "conversation.json"

	// sharePagesDirName holds rendered pages staged for the agent to publish.
	// Distinct from thoughts/shared, which holds the documents themselves.
	sharePagesDirName = "share"

	scratchDirName = "scratch"
)

// Dir is the session-private directory inside a session root.
func Dir(root string) string { return filepath.Join(root, DirName) }

// Manifest is the session manifest's path.
func Manifest(root string) string { return filepath.Join(root, ManifestName) }

// ManifestLock is the advisory lock every manifest read-modify-write holds.
func ManifestLock(root string) string {
	return filepath.Join(Dir(root), manifestLockName)
}

// Src is the directory holding a session's repository worktrees.
func Src(root string) string { return filepath.Join(root, SrcDirName) }

// ThoughtsLink is the session's thoughts symlink.
func ThoughtsLink(root string) string { return filepath.Join(root, ThoughtsDirName) }

// StartContextName is the file in a session's thoughts that holds the context a
// browser start sent.
const StartContextName = "start-context.json"

func StartContext(root string) string { return filepath.Join(root, ThoughtsDirName, StartContextName) }

// Thoughts is the shared artifact directory the workflow writes into.
func Thoughts(root string) string {
	return filepath.Join(root, ThoughtsDirName, SharedDirName)
}

// CanonicalPrompts is where stamped prompt assets live; the discovery files at
// the session root are symlinks into it.
func CanonicalPrompts(root string) string {
	return filepath.Join(Dir(root), canonicalPromptsDirName)
}

// AgyHome is the .gemini root an agy session runs against: a shim holding the
// session's own MCP server, with everything else linked to the user's tree.
func AgyHome(root string) string {
	return filepath.Join(Dir(root), agyHomeDirName)
}

// NotifyScript plays the attention sound for windows of older builds, which
// run it from the session. Current ones play their own copy.
func NotifyScript(root string) string {
	return filepath.Join(Dir(root), notifyScriptName)
}

// WorkbenchLog collects the detached workbench process's stdio. It has no
// terminal to fail into, so a crash after it started answering is only ever
// read here.
func WorkbenchLog(root string) string {
	return filepath.Join(Dir(root), workbenchLogName)
}

// AgentLog records each exit of the session's agent supervisor, and what its
// terminal last printed when one failed. Nothing else survives that death.
func AgentLog(root string) string {
	return filepath.Join(Dir(root), agentLogName)
}

func Brief(root string) string { return filepath.Join(Dir(root), briefName) }

// Handoff is the assistant's escalation brief. When it exists, the prompt
// stamper appends it to the primary mode prompt, so a fresh orchestrator
// starts with the brief in its system prompt.
func Handoff(root string) string {
	return filepath.Join(Dir(root), handoffName)
}

// AgentPID records the agent supervisor's pid, so the workbench
// can signal it to relaunch the runner.
func AgentPID(root string) string {
	return filepath.Join(Dir(root), agentPIDName)
}

// Opened records when the workbench last showed a session, so opening the app
// comes back to the one you were in rather than the newest on disk.
func Opened(root string) string {
	return filepath.Join(Dir(root), openedName)
}

// Conversation records the root conversation the runner last reported, so a
// resume names it rather than guessing the newest.
func Conversation(root string) string {
	return filepath.Join(Dir(root), conversationName)
}

// HandoffPending marks an escalation that still owes the next runner a fresh
// conversation. On disk rather than in the supervisor's memory, so a restart
// between the escalation and the next launch still honours the handoff.
func HandoffPending(root string) string {
	return filepath.Join(Dir(root), handoffPendingName)
}

// InitialPrompt carries an external tool's opening request until the first
// runner launch consumes it. It is session-private and intentionally absent
// from the durable manifest.
func InitialPrompt(root string) string {
	return filepath.Join(Dir(root), initialPromptName)
}

// AgentNotice queues workbench events until a runner hook or launch takes them.
func AgentNotice(root string) string {
	return filepath.Join(Dir(root), agentNoticeName)
}

// AgentNoticeLock is the advisory lock every queue and take of AgentNotice holds.
func AgentNoticeLock(root string) string {
	return filepath.Join(Dir(root), agentNoticeLockName)
}

// SharePages stages the self-contained pages rendered from session documents,
// each one waiting for the agent to hand it to somebody.
func SharePages(root string) string {
	return filepath.Join(Dir(root), sharePagesDirName)
}

// Scratch holds the agents' temporary files. Its contents belong to them.
func Scratch(root string) string {
	return filepath.Join(Dir(root), scratchDirName)
}

// Within reports whether path is base or sits underneath it, and where it sits
// relative to base. It compares spelling only: pass symlink-resolved paths when
// the answer has to survive a link out of the tree.
func Within(base, path string) (string, bool) {
	rel, err := filepath.Rel(filepath.Clean(base), filepath.Clean(path))
	if err != nil || rel == ".." || strings.HasPrefix(rel, ".."+string(filepath.Separator)) {
		return "", false
	}
	return rel, true
}

// SyncCopy reports a copy a sync tool made beside a real file.
func SyncCopy(base string) bool {
	return strings.Contains(base, syncConflictInfix) || strings.HasPrefix(base, syncthingTempPrefix) ||
		strings.Contains(base, conflictedCopyInfix) || strings.Contains(base, conflictInfix)
}
