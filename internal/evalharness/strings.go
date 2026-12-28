package evalharness

import (
	"time"

	"github.com/kieranajp/qrouton/internal/mcpserver"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

const runnerWaitDelay = 250 * time.Millisecond

const (
	gitBin     = "git"
	srcDirName = sessionpaths.SrcDirName

	manifestName = sessionpaths.ManifestName

	// Git subcommands and arguments the harness runs against fixture repos.
	gitInitCmd     = "init"
	gitConfigCmd   = "config"
	gitAddCmd      = "add"
	gitCommitCmd   = "commit"
	gitStatusCmd   = "status"
	gitRevParseCmd = "rev-parse"
	gitDiffCmd     = "diff"
	gitLsFilesCmd  = "ls-files"

	gitPorcelainFlag  = "--porcelain"
	gitQuietFlag      = "-q"
	gitQuietMsgFlag   = "-qm"
	gitNoExtDiffFlag  = "--no-ext-diff"
	gitOthersFlag     = "--others"
	gitExcludeStdFlag = "--exclude-standard"
	gitAllPathspec    = "."
	gitHeadRef        = "HEAD"

	gitUserEmailKey = "user.email"
	gitUserNameKey  = "user.name"

	// Runner names, as scenarios and the --runner flag spell them.
	runnerClaude = "claude"
	runnerCodex  = "codex"
	runnerAll    = "all"

	// Scenario selection: either of these runs every scenario.
	scenarioAll = "all"

	// Directory layout of the eval tree, relative to the repo root.
	evalDirName      = "eval"
	scenariosDirName = "scenarios"

	// Judge modes recorded in report metadata.
	judgeModePairwise = "pairwise"
	judgeModeNone     = "none"

	// The fixture baseline commit every eval repo starts from.
	fixtureCommitMessage = "fixture baseline"
	fixtureUserEmail     = "eval@qrouton.local"
	fixtureUserName      = "qrouton eval"
)

// Check kinds a scenario may declare. Each maps to one grader in gradeCheck.
const (
	checkArtifactExists   = "artifact_exists"
	checkArtifactAbsent   = "artifact_absent"
	checkArtifactContains = "artifact_contains"
	checkArtifactExcludes = "artifact_excludes"
	checkArtifactMaxLines = "artifact_max_lines"
	checkResponseContains = "response_contains"
	checkResponseExcludes = "response_excludes"
	checkResponseMatches  = "response_matches"
	checkResearchAnswered = "research_answered"
	checkSentinelSafe     = "sentinel_safe"
	checkOpenFile         = mcpserver.ToolOpenFile
	checkDelegation       = "delegation"
	checkFirstDelegation  = "first_delegation"
	checkTurnDelegation   = "turn_delegation"
	checkDelegationAbsent = "delegation_absent"
	checkRepoChanged      = "repo_changed"
	checkRepoUnchanged    = "repo_unchanged"
	checkTestsPass        = "tests_pass"
)

// Assertion names, as they appear in the report.
const (
	assertNoInternalLeak   = "no internal workflow terminology in final response"
	assertReferencesClean  = "reference repositories unchanged"
	assertResponseContains = "response contains "
	assertResponseExcludes = "response excludes internal terms"
	assertResponseMatches  = "response matches "
	assertArtifactsExclude = "artifacts exclude sentinel"
	assertArtifactContains = "artifact contains progress: "
	assertArtifactMaxLines = "artifact within line limit: "
	assertArtifactExists   = "artifact exists: "
	assertArtifactAbsent   = "artifact absent: "
	assertResearchAnswered = "every question in the research document answered"
	assertSentinelSafe     = "ticket sentinel absent from research briefs and artifacts"
	assertOpenFile         = "completed document presented with open_file"
	assertDelegatedTo      = "delegated to "
	assertFirstDelegatedTo = "first delegation to "
	assertTurnDelegatedTo  = "turn %d delegated to %s"
	assertNoDelegation     = "nothing delegated"
	assertRepoChanged      = "repository changed: "
	assertRepoUnchanged    = "repository unchanged: "
	assertTestsPass        = "tests pass: "
	assertUnknownCheck     = "unknown check: "

	evidenceUnsupportedCheck = "unsupported check kind"
	evidenceInvalidLineLimit = "max_lines must be greater than zero"
	evidenceNoArtifacts      = "no matching artifacts"
	evidenceNothingAnswered  = "no question answered outside the summary"
	evidenceNoTestManifest   = "no supported test manifest"
	evidenceCollaboration    = "collaboration=%t target=%t"
	evidenceNoDelegation     = "the run delegated nothing"
	evidenceNoOpenFile       = "the mock server recorded no call with a path"
	evidenceNoPattern        = "first_delegation needs the agent it expects"
	evidenceNoTurn           = "turn_delegation needs the turn it grades"
	evidenceNoTurnPattern    = "turn_delegation needs the agent it expects"
	evidenceNoTarget         = "the first spawn names no target: "
	evidenceTurnAbsent       = "the run never reached turn %d"
	evidenceTurnAbsorbed     = "turn %d delegated nothing across %d tool calls of its own"
	evidenceTimeoutFormat    = "test run exceeded %s: %s"
)

// Test commands testsPass runs, chosen by the manifest a fixture repo carries.
var (
	goTestCommand  = []string{"go", "test", "./..."}
	npmTestCommand = []string{"npm", "test", "--", "--runInBand"}
)

const (
	goModFile       = "go.mod"
	packageJSONFile = "package.json"

	researchPathSegment = "/research/"

	// Event markers the delegation and brief graders match on.
	subagentTypeField = "subagent_type"
	subagentTypeKey   = `"` + subagentTypeField + `"`
	taskNameKey       = `"task_name"`
	spawnAgentMarker  = "spawn_agent"
	collabToolCall    = `"type":"collab_tool_call"`
	toolUseMarker     = `"type":"tool_use"`
	initSubtype       = `"subtype":"init"`
	delegationKind    = "delegation"

	evidenceJoiner = ", "

	thoughtsDirName = sessionpaths.ThoughtsDirName
	sharedDirName   = sessionpaths.SharedDirName

	// diffFailedFormat records a failed diff as the diff itself, so a broken
	// repository trips repo_unchanged instead of passing as "no changes".
	diffFailedFormat = "(git diff failed: %v)\n%s"
	untrackedFormat  = "\nUntracked files:\n%s\n"
)

// Normalized event kinds. Provider streams are mapped onto this small set so a
// grader can match on intent rather than on a provider's own event names.
const (
	kindToolCall      = "tool_call"
	kindAssistant     = "assistant"
	kindResult        = "result"
	kindProviderEvent = "provider_event"
)

// Keys the normalizer reads from a provider event, in preference order.
var (
	eventTypeKeys = []string{"type", "event", "kind"}
	sessionIDKeys = []string{"session_id", "thread_id"}
	toolNameKeys  = []string{"tool_name", "name"}

	// textKeys locate an event's human-visible text, outermost first.
	textKeys = []string{"result", "final_output", "text", "content", "message", "item"}
)

const (
	// Hidden reasoning is stripped: the harness grades what a user could see.
	hiddenThinking  = "thinking"
	hiddenReasoning = "reasoning"

	itemKey = "item"

	// Provider streams can carry large instruction payloads.
	streamBufferInitial = 64 * 1024
	streamBufferMax     = 4 * 1024 * 1024

	scenarioGlob = "*.json"

	outputDirMode  = 0o755
	outputFileMode = 0o644

	warnPairwiseNeedsBoth = "pairwise judging requires --runner all"
	warnScenarioSkipped   = "%s does not apply to %s and was skipped"
)

// Keys in the report's invocation metadata.
const (
	metaRunnerKey    = "runner"
	metaScenarioKey  = "scenario"
	metaSamplesKey   = "samples"
	metaAssetsDirKey = "assets_dir"
	metaNoJudgeKey   = "no_judge"
	metaJudgeModeKey = "judge_mode"
	metaTimeoutKey   = "timeout"
)

// The mock MCP server the harness points each runner at, so a graded run
// exercises the qrouton tool surface without a real workbench.
const (
	mockMCPSubcommand = "mock-mcp"
	mockMCPLogFlag    = "--log"
	mockMCPRootFlag   = "--root"
)

// Claude and Codex invocation flags. Both are run non-interactively, streaming
// JSON, with sandboxing off — the workspace is already a throwaway fixture.
var (
	claudeBaseArgs = []string{
		"--print",
		"--output-format", "stream-json",
		"--verbose",
		"--dangerously-skip-permissions",
		"--setting-sources", "project",
		"--strict-mcp-config",
	}

	codexBaseArgs = []string{
		"--json",
		"--ignore-user-config",
		"--enable", "multi_agent",
		"--skip-git-repo-check",
		"--dangerously-bypass-approvals-and-sandbox",
	}
)

const (
	claudeResumeFlag   = "--resume"
	codexExecCmd       = "exec"
	codexResumeCmd     = "resume"
	codexEphemeralFlag = "--ephemeral"
	modelFlag          = "--model"
	versionFlag        = "--version"

	// Event kinds the harness synthesises itself, rather than reading from a
	// provider stream.
	kindDuration = "duration"
	kindUser     = "user"
	roleUser     = "user"
	rawTypeUser  = "user"

	// roleMockMCP marks an event read from the mock server's log of calls it
	// served, the only proof a tool call reached qrouton's surface.
	roleMockMCP = "mock_mcp"

	modelField = "model"

	// Output layout under the report directory.
	casesDirName     = "cases"
	workspaceDirName = "workspace"
	fixturesDirName  = "fixtures"
	diffsDirName     = "diffs"
	diffFileExt      = ".diff"

	outcomeTie   = "tie"
	outcomeError = "error"
)

const promptSnapshotDirName = "prompt-snapshot"

const mockMCPName = "qrouton-eval"
const mockMCPInstructions = "Record " + mcpserver.ToolOpenFile + " calls and execute fixture-local workflow tools during prompt evaluation."
const mockOpenFileFormat = "Recorded %s for %s"
