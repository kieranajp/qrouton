package core

import (
	"bufio"
	"context"
	"encoding/json"
	"errors"
	"net"
	"os"

	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/ticket"
	"github.com/kieranajp/qrouton/internal/vault"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// controlHooks is what the socket may change about the running session that is
// not a window.
type controlHooks struct {
	bugReports *BugReports
	vault      *vault.Set
	thoughts   func() []config.ThoughtsRoot
	// search lends a vault search its context, and its release.
	search    func() (context.Context, func(), error)
	picker    func(req workbench.PickerRequest) error
	attention func(activity string, generation uint64)
	// ring asks for the session's chime, which it may already have had.
	ring       func()
	generation func(req workbench.RunnerGenerationRequest)
	lifecycle  func(req workbench.DelegatedLifecycleRequest)
	agentEvent func(req workbench.AgentEventRequest)
	openTicket func(url, prompt string) (string, error)
	focus      func()
	launch     func(workbench.LaunchRequest) (workbench.LaunchAnswer, func())
	stop       func(workbench.StopRequest) (workbench.StopAnswer, func())
	restart    func(workbench.RestartRequest) (workbench.RestartAnswer, func())
	status     func() workbench.StatusAnswer
}

// control serves the workbench port over a unix socket: one request per
// connection, newline-delimited JSON.
type control struct {
	listener net.Listener
	socket   string
	windows  *Windows
	// owner is the session this listener speaks for. A handler bound to a
	// listener cannot address another session.
	owner *SessionState
	hooks controlHooks
}

func serveControl(socket string, windows *Windows, owner *SessionState, hooks controlHooks) (*control, error) {
	// A stale socket from a process that died without unlinking would otherwise
	// make every later run fail to bind.
	_ = os.Remove(socket)
	listener, err := net.Listen(socketNetwork, socket)
	if err != nil {
		return nil, err
	}
	c := &control{listener: listener, socket: socket, windows: windows, owner: owner, hooks: hooks}
	go c.accept()
	return c, nil
}

func (c *control) accept() {
	for {
		conn, err := c.listener.Accept()
		if err != nil {
			return
		}
		go c.handle(conn)
	}
}

func (c *control) handle(conn net.Conn) {
	defer conn.Close()
	line, err := bufio.NewReader(conn).ReadBytes('\n')
	if err != nil {
		return
	}
	var req workbench.Request
	if err := json.Unmarshal(line, &req); err != nil {
		c.answer(conn, workbench.Response{Error: err.Error()})
		return
	}
	res := c.dispatch(req)
	c.answer(conn, res)
	if res.Then != nil {
		res.Then()
	}
}

func (c *control) answer(conn net.Conn, res workbench.Response) {
	body, err := json.Marshal(res)
	if err != nil {
		body, _ = json.Marshal(workbench.Response{Error: err.Error()})
	}
	_, _ = conn.Write(append(body, '\n'))
}

// guard is a precondition on a request, checked in the order its operation
// lists them.
type guard func(*control, workbench.Request) error

type handler struct {
	guards []guard
	run    func(*control, workbench.Request) (workbench.Response, error)
}

// handlers is every operation the control socket serves. An operation is one
// entry: its guards, and a body that may assume they passed. A returned error
// becomes the response's Error; dispatch is the only place that conversion
// happens.
var handlers = map[string]handler{
	workbench.OpQueueBugReport: {
		guards: []guard{needsSession, needsBugReports},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			if req.BugReport == nil || req.ID != req.BugReport.ID {
				return workbench.Response{}, ErrBugReportInvalid
			}
			out, err := c.hooks.bugReports.queue(c.owner, *req.BugReport)
			return workbench.Response{BugReport: &out}, err
		},
	},
	workbench.OpBugReportStatus: {
		guards: []guard{needsSession, needsBugReports},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			out, err := c.hooks.bugReports.status(c.owner, req.ID)
			return workbench.Response{BugReport: &out}, err
		},
	},
	workbench.OpCancelBugReport: {
		guards: []guard{needsSession, needsBugReports},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			out, err := c.hooks.bugReports.cancel(c.owner, req.ID)
			return workbench.Response{BugReport: &out}, err
		},
	},
	workbench.OpFocusAsset: {
		guards: []guard{needsSession, needsAssetFocus},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			selected, err := c.windows.focusAsset(c.owner, req.ID, req.AssetFocus.Index, true)
			return workbench.Response{AssetSelection: &selected}, err
		},
	},
	workbench.OpOpen: {
		guards: []guard{needsOptions, needsSession},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			id, err := c.windows.openAgentWindow(c.owner, *req.Options)
			if err == nil && req.Options.Attention && c.hooks.ring != nil {
				c.hooks.ring()
			}
			return workbench.Response{ID: id}, err
		},
	},
	workbench.OpClose: {
		guards: []guard{needsSession, needsOwnedWindow},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			return workbench.Response{ID: req.ID}, c.windows.Close(req.ID)
		},
	},
	workbench.OpRead: {
		guards: []guard{needsSession, needsOwnedWindow},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			read, err := c.windows.readWindow(req.ID, req.Full)
			return workbench.Response{ID: req.ID, Text: read.Text, Terminal: read.Terminal}, err
		},
	},
	workbench.OpViewport: {
		guards: []guard{needsSession},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			viewport, err := c.windows.viewport(c.owner, req.ID)
			return workbench.Response{ID: req.ID, Viewport: viewport}, err
		},
	},
	workbench.OpExists: {
		guards: []guard{needsSession},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			return workbench.Response{ID: req.ID, Exists: needsOwnedWindow(c, req) == nil}, nil
		},
	},
	workbench.OpList: {
		guards: []guard{needsSession},
		run: func(c *control, _ workbench.Request) (workbench.Response, error) {
			ids := []string{}
			for _, id := range c.windows.list() {
				if needsOwnedWindow(c, workbench.Request{ID: id}) == nil {
					ids = append(ids, id)
				}
			}
			return workbench.Response{IDs: ids}, nil
		},
	},
	workbench.OpPicker: {
		guards: []guard{needsPickerRequest, needsSession},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			if c.hooks.picker == nil {
				return workbench.Response{}, nil
			}
			picker := *req.Picker
			picker.SessionRoot = c.owner.Root()
			return workbench.Response{}, c.hooks.picker(picker)
		},
	},
	workbench.OpAttention: {
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			if c.hooks.attention != nil {
				c.hooks.attention(req.Activity, req.Generation)
			}
			return workbench.Response{}, nil
		},
	},
	workbench.OpRunnerGeneration: {
		guards: []guard{needsSession, needsRunnerGeneration},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			if c.hooks.generation != nil {
				c.hooks.generation(*req.RunnerGeneration)
			}
			return workbench.Response{}, nil
		},
	},
	workbench.OpDelegatedLifecycle: {
		guards: []guard{needsSession, needsLifecycle},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			if c.hooks.lifecycle != nil {
				c.hooks.lifecycle(*req.Lifecycle)
			}
			return workbench.Response{}, nil
		},
	},
	workbench.OpAgentEvent: {
		guards: []guard{needsSession, needsAgentEvent},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			if c.hooks.agentEvent != nil {
				c.hooks.agentEvent(*req.AgentEvent)
			}
			return workbench.Response{}, nil
		},
	},
	workbench.OpVaultSearch: {
		guards: []guard{needsSession, needsVault},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			if req.VaultSearch == nil {
				return workbench.Response{}, ErrNoVaultRequest
			}
			thoughts, err := SessionThoughts(c.hooks.vault, c.hooks.thoughts(), c.owner.Root())
			if err != nil {
				return workbench.Response{}, err
			}
			ctx, release, err := c.hooks.search()
			if err != nil {
				return workbench.Response{}, err
			}
			defer release()
			res, err := thoughts.Search(ctx, *req.VaultSearch)
			return workbench.Response{VaultResult: &res}, err
		},
	},
	workbench.OpVaultRead: {
		guards: []guard{needsSession, needsVault},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			if req.VaultRead == nil {
				return workbench.Response{}, ErrNoVaultRequest
			}
			thoughts, err := SessionThoughts(c.hooks.vault, c.hooks.thoughts(), c.owner.Root())
			if err != nil {
				return workbench.Response{}, err
			}
			excerpt, err := thoughts.Read(*req.VaultRead)
			return workbench.Response{VaultExcerpt: &excerpt}, err
		},
	},
	workbench.OpOpenTicket: {
		guards: []guard{needsProcessIngress, needsTicket},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			canonical, err := ticket.Canonical(req.Ticket.URL)
			if err != nil {
				return workbench.Response{}, err
			}
			outcome, err := c.hooks.openTicket(canonical, req.Ticket.Prompt)
			if c.hooks.focus != nil && (err == nil || errors.Is(err, assembly.ErrDraftConflict)) {
				c.hooks.focus()
			}
			return workbench.Response{Outcome: outcome}, err
		},
	},
	workbench.OpLaunch: {
		guards: []guard{needsProcessIngress, needsLaunch},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			answer, then := c.hooks.launch(*req.Launch)
			return workbench.Response{Launch: &answer, Then: then}, nil
		},
	},
	workbench.OpStop: {
		guards: []guard{needsProcessIngress, needsStop},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			answer, then := c.hooks.stop(*req.Stop)
			return workbench.Response{Stop: &answer, Then: then}, nil
		},
	},
	workbench.OpRestart: {
		guards: []guard{needsProcessIngress, needsRestart},
		run: func(c *control, req workbench.Request) (workbench.Response, error) {
			answer, then := c.hooks.restart(*req.Restart)
			return workbench.Response{Restart: &answer, Then: then}, nil
		},
	},
	workbench.OpStatus: {
		guards: []guard{needsProcessIngress},
		run: func(c *control, _ workbench.Request) (workbench.Response, error) {
			if c.hooks.status == nil {
				return workbench.Response{}, ErrNoStatus
			}
			answer := c.hooks.status()
			return workbench.Response{Status: &answer}, nil
		},
	},
}

func needsStop(c *control, req workbench.Request) error {
	if c.hooks.stop == nil || req.Stop == nil {
		return ErrNoStop
	}
	return nil
}

func needsRestart(c *control, req workbench.Request) error {
	if c.hooks.restart == nil || req.Restart == nil {
		return ErrNoRestart
	}
	return nil
}

func needsLaunch(c *control, req workbench.Request) error {
	if c.hooks.launch == nil || req.Launch == nil {
		return ErrNoLaunch
	}
	return nil
}

func needsSession(c *control, _ workbench.Request) error {
	if c.owner == nil {
		return ErrNoSession
	}
	return nil
}

func needsBugReports(c *control, _ workbench.Request) error {
	if c.hooks.bugReports == nil {
		return ErrBugReportInvalid
	}
	return nil
}

func needsVault(c *control, _ workbench.Request) error {
	if c.hooks.vault == nil || c.hooks.thoughts == nil || c.hooks.search == nil {
		return ErrNoVault
	}
	return nil
}

func needsOwnedWindow(c *control, req workbench.Request) error {
	return c.windows.with(req.ID, func(window *agentWindow) error {
		if window.session != c.owner {
			return noSuchWindow(req.ID)
		}
		return nil
	})
}

// needsProcessIngress admits only the published process endpoint: a session's
// listener has an owner, and the hook is installed on that one endpoint alone.
func needsProcessIngress(c *control, _ workbench.Request) error {
	if c.owner != nil || c.hooks.openTicket == nil {
		return ErrProcessIngressOnly
	}
	return nil
}

func needsOptions(_ *control, req workbench.Request) error {
	if req.Options == nil {
		return ErrNoWindowOptions
	}
	return nil
}

func needsPickerRequest(_ *control, req workbench.Request) error {
	if req.Root == "" || req.Picker == nil {
		return ErrNoSessionRoot
	}
	return nil
}

func needsRunnerGeneration(_ *control, req workbench.Request) error {
	if req.RunnerGeneration == nil || req.RunnerGeneration.Generation == 0 {
		return ErrNoRunnerGeneration
	}
	return nil
}

func needsLifecycle(_ *control, req workbench.Request) error {
	if req.Lifecycle == nil {
		return ErrNoDelegatedLifecycle
	}
	return nil
}

func needsAgentEvent(_ *control, req workbench.Request) error {
	if req.AgentEvent == nil {
		return ErrNoAgentEvent
	}
	return nil
}

func needsTicket(_ *control, req workbench.Request) error {
	if req.Ticket == nil || req.Ticket.URL == "" {
		return ErrNoTicket
	}
	return nil
}

func (c *control) dispatch(req workbench.Request) workbench.Response {
	h, ok := handlers[req.Op]
	if !ok {
		return workbench.Response{Error: unknownOperation(req.Op).Error()}
	}
	for _, check := range h.guards {
		if err := check(c, req); err != nil {
			return workbench.Response{Error: err.Error()}
		}
	}
	res, err := h.run(c, req)
	if err != nil {
		return workbench.Response{Error: err.Error()}
	}
	return res
}

func (c *control) Close() error {
	err := c.listener.Close()
	_ = os.Remove(c.socket)
	return err
}

func needsAssetFocus(_ *control, req workbench.Request) error {
	if req.AssetFocus == nil {
		return ErrNoAssetFocus
	}
	return nil
}
