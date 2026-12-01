package theme

// Role names, which are the custom property names without their dashes.
const (
	RoleAccentAction      = "accent-action"
	RoleAccentLabel       = "accent-label"
	RoleAccentLiteral     = "accent-literal"
	RoleActionDestructive = "action-destructive"
	RoleStateSelected     = "state-selected"
	RoleStateSuccess      = "state-success"
	RoleStateRunning      = "state-running"
	RoleStateFailed       = "state-failed"
	RoleStateWaiting      = "state-waiting"
	RoleStateGuided       = "state-guided"
	RoleAttentionUnread   = "attention-unread"
	RoleAttentionNeedsYou = "attention-needs-you"
	RoleRepoEditing       = "role-editing"
	RoleRepoReference     = "role-reference"
	RoleRepoOff           = "role-off"
	RoleArtifactPlan      = "artifact-plan"
	RoleArtifactSpec      = "artifact-spec"
	RoleArtifactResearch  = "artifact-research"
	RoleArtifactNote      = "artifact-note"
	RoleArtifactExplainer = "artifact-explainer"
	RoleArtifactAudit     = "artifact-audit"
	RoleArtifactTodo      = "artifact-todo"
	RolePullOpen          = "pr-open"
	RolePullMerged        = "pr-merged"
	RolePullClosed        = "pr-closed"
	RolePullDraft         = "pr-draft"
)

const (
	Path      = "/tokens/colors.css"
	MediaType = "text/css; charset=utf-8"

	stickerPrefix = "sticker-"

	cssHeader = "/* Catppuccin Macchiato, rendered from internal/theme. The neutral ramp is\n" +
		"   the palette verbatim; each accent carries one job and must not be reused.\n" +
		"   No copy is checked in: the workbench serves this, and a shared page\n" +
		"   carries it. */\n"
	cssRootOpen  = ":root {\n"
	cssRootClose = "}\n"

	cssRoleComment  = "\n  /* one job each; do not borrow */\n"
	cssAliasComment = "\n  /* what a shade is for */\n"

	cssIndent       = "  "
	cssVarPrefix    = "--"
	cssNameValueSep = ": "
	cssTerminator   = ";\n"
	cssRefOpen      = "var(--"
	cssRefClose     = ")"
)
