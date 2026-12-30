package agentevent

import (
	"encoding/json"
	"errors"
	"io"
	"time"

	"github.com/kieranajp/qrouton/internal/workbench"
)

var errUnreportedHook = errors.New("nothing to report from this hook")

type agyPayload struct {
	HookEventName      string `json:"hookEventName"`
	ConversationID     string `json:"conversationId"`
	RootConversationID string `json:"rootConversationId"`
	Cwd                string `json:"cwd"`
	ToolCall           struct {
		ID   string          `json:"id"`
		Name string          `json:"name"`
		Args json.RawMessage `json:"args"`
	} `json:"toolCall"`
	Error             string `json:"error"`
	FullyIdle         bool   `json:"fullyIdle"`
	TerminationReason string `json:"terminationReason"`
}

// agyTools gives each tool the name and main argument the workbench reads.
var agyTools = map[string]struct{ name, from, to string }{
	"run_command":     {toolBash, "CommandLine", "command"},
	"read_file":       {toolRead, "Path", "file_path"},
	"write_file":      {toolWrite, "Path", "file_path"},
	"edit_file":       {toolEdit, "Path", "file_path"},
	"search_web":      {toolWebSearch, "query", "query"},
	"invoke_subagent": {ToolAgent, "Role", "description"},
	"ask_question":    {ToolAskUserQuestion, "questions", "questions"},
}

// ReduceAgy decodes one Antigravity hook payload into the event the workbench
// is sent. A payload that cannot say which agent it came from is refused.
func ReduceAgy(provider, root string, input io.Reader) (workbench.AgentEventRequest, error) {
	at := time.Now().UTC()
	var p agyPayload
	if err := json.NewDecoder(input).Decode(&p); err != nil {
		return workbench.AgentEventRequest{}, err
	}
	if p.ConversationID == "" || p.RootConversationID == "" {
		return workbench.AgentEventRequest{}, errUnreportedHook
	}
	event := workbench.AgentEventRequest{Provider: provider, Timestamp: at}
	child := p.ConversationID != p.RootConversationID
	if child {
		event.AgentID, event.AgentType = truncate(p.ConversationID, IDLimit), agySubagentType
	}
	switch p.HookEventName {
	case HookPreInvocation:
		event.Hook = HookUserPromptSubmit
		if child {
			event.Hook = HookSubagentStart
		}
	case HookPreToolUse, HookPostToolUse:
		event.Hook = p.HookEventName
		if p.HookEventName == HookPostToolUse && p.Error != "" {
			event.Hook, event.Message = HookPostToolUseFailure, p.Error
		}
		agyTool(&event, p, root)
	case HookStop:
		event.Hook, event.FullyIdle, event.Message = HookStop, p.FullyIdle && !child, p.Error
		if child {
			event.Hook = HookSubagentStop
		} else if p.TerminationReason == agyTerminatedByError {
			event.Hook = HookStopFailure
			if p.Error == "" {
				event.Message = agyErrorUnexplained
			}
		}
	default:
		return workbench.AgentEventRequest{}, errUnreportedHook
	}
	event.Message = truncate(event.Message, MessageLimit)
	return event, nil
}

func agyTool(event *workbench.AgentEventRequest, p agyPayload, root string) {
	name, args := p.ToolCall.Name, p.ToolCall.Args
	if name == agyManageSubagents && event.Hook == HookPostToolUse {
		var in struct {
			Action          string
			ConversationIds []string
		}
		_ = json.Unmarshal(args, &in)
		switch in.Action {
		case agyKill:
			for _, id := range in.ConversationIds {
				event.Killed = append(event.Killed, truncate(id, IDLimit))
			}
		case agyKillAll:
			event.FullyIdle = event.AgentID == ""
		}
	}
	if tool, ok := agyTools[name]; ok {
		var given map[string]json.RawMessage
		_ = json.Unmarshal(args, &given)
		name = tool.name
		args, _ = json.Marshal(map[string]json.RawMessage{tool.to: given[tool.from]})
	}
	target := Target(name, args)
	if name == toolBash {
		event.PullRequestCreated = event.Hook == HookPostToolUse && createsPullRequest.MatchString(bashCommand(args))
		target = TrimCommand(target, p.Cwd, root)
	}
	event.ToolUseID, event.Tool = truncate(p.ToolCall.ID, IDLimit), truncate(name, IDLimit)
	event.Target = truncate(target, TargetLimit)
}
