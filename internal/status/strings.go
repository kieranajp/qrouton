package status

import (
	"github.com/kieranajp/qrouton/internal/kinds"
	"github.com/kieranajp/qrouton/prompts"
)

const (
	modeAssistantLabel = "ASSISTANT"
	modeRPILabel       = "RPI"

	KindNote = "NOTE"
	// KindSlides lists a deck that no other kind claims.
	KindSlides = "SLIDES"
	untitled   = "Untitled"

	// unsortedGallery holds the media that is in no subfolder.
	unsortedGallery = "Unsorted"

	repoSeparator  = "/"
	fieldSeparator = " "
	markdownSuffix = ".md"

	StageResearch  = "research"
	StagePlan      = "plan"
	StageImplement = "implement"

	legacyQuestionsSuffix = "-questions.md"
)

// A switch to guided waits for the agent's summary, then replaces the agent.
const (
	SwitchWriting   = "writing"
	SwitchSwitching = "switching"
	SwitchFailed    = "failed"
)

// A pull request row's state, which sets its icon and colour.
const (
	PullRequestStateOpen   = "open"
	PullRequestStateDraft  = "draft"
	PullRequestStateMerged = "merged"
	PullRequestStateClosed = "closed"
)

// A pull request row's review tag; empty when GitHub reports neither.
const (
	PullRequestReviewApproved         = "approved"
	PullRequestReviewChangesRequested = "changes-requested"
)

var (
	researchDir = kinds.Research.Dir
	plansDir    = kinds.Plan.Dir
	auditsDir   = kinds.Audit.Dir
	todosDir    = kinds.Todo.Dir
)

const (
	AuditHeadingSummary     = prompts.AuditHeadingSummary
	AuditHeadingDuplicated  = prompts.AuditHeadingDuplicated
	AuditHeadingDead        = prompts.AuditHeadingDead
	AuditHeadingHomegrown   = prompts.AuditHeadingHomegrown
	AuditHeadingVolkswagen  = prompts.AuditHeadingVolkswagen
	legacyVolkswagenHeading = prompts.LegacyAuditHeadingVolkswagen
)

const (
	tellsKey    = "tells"
	sectionsKey = "sections"
	fieldsKey   = "fields"
	triageField = "Triage"
	fieldColon  = ":"
)

// What a reader is told about an audit's names, in the desktop and by the agent.
const (
	auditUnclosedProblem  = `The frontmatter is never closed, so qrouton cannot read it.`
	auditMalformedProblem = `The frontmatter is not valid YAML, so qrouton cannot read it; a value that holds a colon needs quotes.`

	auditTellsFormat    = `"tells:" must be a list using only these names: %s.`
	auditSectionsFormat = `"sections:" must be a list with at least one name; put quotes round a name that holds a colon.`
	auditFieldsFormat   = `"fields:" must be a list of names; put quotes round a name that YAML would misread.`

	auditBlankNameFormat    = `"%s:" holds a blank name.`
	auditControlNameFormat  = `"%s:" holds a name with a line break or control character.`
	auditRepeatedNameFormat = `"%s" is listed more than once in "%s:".`
	auditSummaryNameFormat  = `"%s" cannot be a section for findings.`
	auditTellNameFormat     = `"%s" is already chosen by "tells:", so "sections:" must not list it.`
	auditFieldColonFormat   = `The field name "%s" must not hold a colon.`
	auditFieldTriageFormat  = `"Triage" cannot be a custom field, because it holds the decision.`

	auditMissingFormat         = `No heading is called "%s".`
	auditTwinFormat            = `%d headings are called "%s".`
	auditUnnamedFormat         = `"%s" holds %s but the frontmatter does not name it.`
	auditSummaryFindingsFormat = `"%s" holds %s, which must move to another section.`
	auditUntitledFormat        = `A section with no name holds %s.`
	auditOutsideFormat         = `The document has %s outside any "##" section.`
	auditRepeatedIDFormat      = `%s is used by more than one finding. Renumber the repeats.`
	auditRepeatedIDsFormat     = `%s and %s are each used by more than one finding. Renumber the repeats.`

	oneFinding     = "1 finding"
	findingsFormat = "%d findings"
)

var auditTells = prompts.AuditTells()

var legacyTells = func() []string {
	var out []string
	for _, tell := range auditTells {
		if tell.LegacyDefault {
			out = append(out, tell.Slug)
		}
	}
	return out
}()

// Activity is what the workbench observes. Waiting only ever comes from the
// runner's own hook, so a runner without one never reports it.
const (
	ActivityWorking = "working"
	ActivityWaiting = "waiting"
	ActivityIdle    = "idle"

	// ActivityTurnEnded is the runner saying its own turn is over. It is never
	// displayed: it becomes waiting, or nothing while delegated work runs.
	ActivityTurnEnded = "turn-ended"
)

const (
	AgentAttentionUnread  = "unread"
	AgentAttentionNone    = "none"
	AgentAttentionUnknown = "unknown"

	AgentCoverageFull = "full"
	AgentCoverageRoot = "root"
	AgentCoverageNone = "none"

	// AgentState is one agent's state. Idle is only ever the PTY's timing, for
	// a runner that reports no tool calls.
	AgentStateWorking       = "working"
	AgentStateWaitingAgents = "waiting_agents"
	AgentStateNeedsYou      = "needs_you"
	AgentStateYourTurn      = "your_turn"
	AgentStateIdle          = "idle"
	AgentStateDone          = "done"
	AgentStateFailed        = "failed"
	AgentStateEnded         = "ended"
)
