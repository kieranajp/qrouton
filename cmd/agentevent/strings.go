package agentevent

import (
	eventlog "github.com/kieranajp/qrouton/internal/agentevent"
	"github.com/kieranajp/qrouton/internal/launch"
)

const (
	eventCommandName  = launch.AgentEventSubcommand
	eventCommandUsage = "pass an agent's hook event from stdin to the workbench"

	workbenchJSONFlag  = launch.WorkbenchJSONFlag
	workbenchJSONUsage = "workbench handle stamped by the launcher"
	generationFlag     = launch.GenerationFlag
	generationUsage    = "runner generation stamped by the supervisor"
	providerFlag       = launch.ProviderFlag
	providerUsage      = "runner provider that emitted the event"

	hookNotification = eventlog.HookNotification
	hookStop         = eventlog.HookStop

	signalTimeout = eventlog.SignalTimeout
)

const (
	noticeCommandName  = launch.AgentNoticeSubcommand
	noticeCommandUsage = "give the main agent the notices queued for it"

	sessionRootFlag  = launch.SessionRootFlag
	sessionRootUsage = "qrouton session root"
)
