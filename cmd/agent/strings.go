package agent

import "github.com/kieranajp/qrouton/internal/launch"

const (
	commandName  = launch.AgentSubcommand
	commandUsage = "run a session's agent, and relaunch it when the session's mode changes"

	sessionRootFlag  = launch.SessionRootFlag
	sessionRootUsage = "qrouton session root"

	runnerFlag  = launch.RunnerFlag
	runnerUsage = "coding agent to launch (claude, codex, opencode or agy)"

	profileFlag  = launch.ProfileFlag
	profileUsage = "account to launch it on; the default when absent"

	workbenchJSONFlag  = launch.WorkbenchJSONFlag
	workbenchJSONUsage = "workbench handle stamped by the launcher"

	editorJSONFlag  = launch.EditorJSONFlag
	editorJSONUsage = "resolved editor configuration"

	resumeFlag  = launch.ResumeFlag
	resumeUsage = "continue the agent's previous conversation on first launch"
)
