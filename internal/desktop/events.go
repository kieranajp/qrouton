package desktop

import (
	"context"
	"errors"
	"log"
	"strconv"
	"sync"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/api/pagejson"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

// emitter puts one payload in front of every page.
type emitter func(event string, payload any)

// translator turns the core's event stream back into the page's named events.
// It owns those names, and remembers the last event so a resubscribe resumes.
type translator struct {
	link         *daemonLink
	reg          *registration
	chrome       *Chrome
	events       qroutonv1.EventServiceClient
	windows      qroutonv1.WindowServiceClient
	terminals    *terminals
	emit         emitter
	capabilities *answerer
	after        uint64
	covered      uint64
	// reborn is set while the page still shows a daemon that has gone.
	reborn bool
}

// eventStream holds its call open until end, whether or not it is read.
type eventStream struct {
	grpc.ServerStreamingClient[qroutonv1.SubscribeResponse]
	end context.CancelFunc
}

// reason is what the core ended the stream with. A call made as the core goes
// finds only a dead connection, while the stream was told why.
func (s *eventStream) reason(err error) error {
	for {
		if _, ended := s.Recv(); ended != nil {
			if errors.Is(api.FromStatus(ended), api.ErrWorkbenchStopped) {
				return ended
			}
			return err
		}
	}
}

// subscribe returns once the core has registered the stream, so nothing
// published after it is missed.
func (t *translator) subscribe(ctx context.Context) (*eventStream, error) {
	stream, err := t.openStream(ctx)
	if status.Code(err) == codes.Unauthenticated {
		changed, err := t.reg.hello(ctx)
		if err != nil {
			return nil, err
		}
		if changed {
			t.after, t.reborn = 0, true
			if t.terminals != nil {
				t.terminals.forget()
			}
			if t.capabilities != nil {
				t.capabilities.restart()
			}
		}
		return t.openStream(ctx)
	}
	return stream, err
}

func (t *translator) openStream(ctx context.Context) (opened *eventStream, err error) {
	ctx, end := context.WithCancel(ctx)
	defer func() {
		if err != nil {
			end()
		}
	}()
	req := &qroutonv1.SubscribeRequest{AfterSeq: t.after}
	if t.chrome != nil {
		req.Session, req.FollowHost = t.chrome.target(), true
	}
	stream, err := t.events.Subscribe(ctx, req)
	if err != nil {
		return nil, err
	}
	header, err := stream.Header()
	if err != nil {
		return nil, err
	}
	// gRPC reports a refusal before the headers on the first Recv.
	if header == nil {
		_, err := stream.Recv()
		return nil, err
	}
	if t.after == 0 {
		if seq := header.Get(api.SeqHeader); len(seq) == 1 {
			t.after, _ = strconv.ParseUint(seq[0], 10, 64)
		}
	}
	return &eventStream{ServerStreamingClient: stream, end: end}, nil
}

// run delivers stream until it ends, then resubscribes until ctx is done.
func (t *translator) run(ctx context.Context, stream *eventStream) {
	logged := false
	var regaining sync.WaitGroup
	defer regaining.Wait()
	for {
		// The stream is already registered, so it buffers events while the snapshot is in flight.
		err := t.snapshot(ctx)
		if err == nil && t.link != nil {
			t.link.attached()
			if t.reborn {
				t.reborn = false
				t.link.reborn()
			}
		}
		for err == nil {
			var resp *qroutonv1.SubscribeResponse
			resp, err = stream.Recv()
			if err != nil {
				break
			}
			logged = false
			t.after = resp.GetEvent().GetSeq()
			event := resp.GetEvent()
			if event.GetResync() != nil {
				log.Printf(resyncLogFormat, event.GetSeq())
				err = t.snapshot(ctx)
				continue
			}
			if t.coveredBySnapshot(event) {
				continue
			}
			if chrome := event.GetChrome(); chrome != nil && t.chrome != nil && chrome.GetSlug() != *t.chrome.target() {
				err = t.snapshot(ctx)
			} else {
				t.deliver(event)
			}
			if change := event.GetTerminalControl(); change != nil && !change.GetControlled() {
				regaining.Go(func() {
					if err := t.terminals.regain(ctx, change.GetTerminalId(), change.GetLifetime()); err != nil && ctx.Err() == nil {
						log.Printf(regainLogFormat, change.GetTerminalId(), err)
					}
				})
			}
		}
		if status.Code(err) == codes.Unavailable {
			err = stream.reason(err)
		}
		stream.end()
		if errors.Is(api.FromStatus(err), api.ErrWorkbenchStopped) {
			t.link.stopped()
		}
		if ctx.Err() == nil && !logged {
			log.Printf(streamEndedLogFormat, err)
			logged = true
		}
		for {
			select {
			case <-ctx.Done():
				return
			case <-time.After(resubscribeDelay):
			}
			next, err := t.subscribe(ctx)
			if err == nil {
				stream = next
				t.reattach(ctx)
				break
			}
			t.link.recover(ctx, err)
		}
	}
}

func (t *translator) coveredBySnapshot(event *qroutonv1.Event) bool {
	return event.GetSeq() <= t.covered && (event.GetChrome() != nil || event.GetWindowsOpened() != nil || event.GetAgentTree() != nil)
}

func (t *translator) snapshot(ctx context.Context) error {
	view, err := t.events.Snapshot(ctx, &qroutonv1.EventServiceSnapshotRequest{})
	if err != nil {
		return err
	}
	t.covered = view.GetSeq()
	if chrome := view.GetChrome(); chrome != nil {
		t.deliver(&qroutonv1.Event{Payload: &qroutonv1.Event_Chrome{Chrome: chrome}})
	}
	if tabs := view.GetSurfaces(); tabs != nil {
		t.deliver(&qroutonv1.Event{Payload: &qroutonv1.Event_WindowsOpened{WindowsOpened: tabs}})
	}
	if tree := view.GetTree(); tree != nil {
		t.deliver(&qroutonv1.Event{Payload: &qroutonv1.Event_AgentTree{AgentTree: &qroutonv1.AgentTreeChanged{Slug: view.GetChrome().GetSlug(), Tree: tree}}})
	}
	return nil
}

// Reattach even idle mounts. Replay the whole ring, then start or size what
// nobody else drives, as the page's own Start would have.
func (t *translator) reattach(ctx context.Context) {
	mark := t.terminals.mountMark()
	listed, err := t.windows.ListTerminals(ctx, &qroutonv1.ListTerminalsRequest{})
	if err != nil {
		if ctx.Err() == nil {
			log.Printf(reattachLogFormat, err)
		}
		return
	}
	mounted := t.terminals.mountedOf(mark, listed.GetTerminals())
	for _, terminal := range listed.GetTerminals() {
		id := terminal.GetTerminalId()
		if !mounted[id] {
			continue
		}
		m := t.terminals.mounting(id)
		if m == nil {
			continue
		}
		err := t.terminals.observe(ctx, m, id, terminal.GetLifetime())
		switch status.Code(err) {
		case codes.OK:
		case codes.NotFound:
			t.emit(terminalEvent(terminal.GetKind(), ptyExitEvent, windowExitEvent)+id, -1)
		}
	}
}

// stopFollowing hands the host's navigation to another window at once, where
// a broken connection would hold it for the grace period.
func (t *translator) stopFollowing() {
	ctx, cancel := context.WithTimeout(context.Background(), farewellTimeout)
	defer cancel()
	_, _ = t.events.Snapshot(ctx, &qroutonv1.EventServiceSnapshotRequest{Session: new(string)})
}

func (t *translator) deliver(event *qroutonv1.Event) {
	switch payload := event.GetPayload().(type) {
	case *qroutonv1.Event_Ollama:
		t.emit(ollamaEvent, pagejson.Marshal(payload.Ollama))
	case *qroutonv1.Event_Dashboard:
		t.emit(dashboardEvent, pagejson.Marshal(payload.Dashboard))
	case *qroutonv1.Event_Chrome:
		if t.chrome != nil {
			slug := payload.Chrome.GetSlug()
			t.chrome.shown.Store(&slug)
		}
		t.emit(chromeEvent, pagejson.Marshal(payload.Chrome))
	case *qroutonv1.Event_AgentTree:
		t.emit(agentTreeEvent+payload.AgentTree.GetSlug(), pagejson.Marshal(payload.AgentTree.GetTree()))
	case *qroutonv1.Event_WindowsOpened:
		t.emit(windowsEvent, pagejson.Marshal(payload.WindowsOpened))
	case *qroutonv1.Event_WindowContent:
		t.emit(windowContentEvent+payload.WindowContent.GetId(), pagejson.Marshal(payload.WindowContent.GetDocument()))
	case *qroutonv1.Event_WindowDiagram:
		t.emit(windowDiagramEvent+payload.WindowDiagram.GetId(), pagejson.Marshal(payload.WindowDiagram.GetDiagram()))
	case *qroutonv1.Event_TerminalControl:
		change := payload.TerminalControl
		t.terminals.remember(change.GetTerminalId(), change.GetLifetime(), change.GetGeneration(), change.GetRevision())
		t.emit(terminalControlEvent+change.GetTerminalId(), heldTerminal{Held: change.GetGeneration() != 0,
			Cols: int(change.GetSize().GetCols()), Rows: int(change.GetSize().GetRows())})
	case *qroutonv1.Event_TerminalOutput:
		output := payload.TerminalOutput
		t.emit(terminalEvent(output.GetKind(), ptyDataEvent, windowDataEvent)+output.GetTerminalId(), pagejson.Marshal(output))
	case *qroutonv1.Event_TerminalExit:
		exit := payload.TerminalExit
		t.emit(terminalEvent(exit.GetKind(), ptyExitEvent, windowExitEvent)+exit.GetTerminalId(), int(exit.GetCode()))
	case *qroutonv1.Event_RepositoryRefresh:
		t.emit(reposRefreshEvent, pagejson.Marshal(payload.RepositoryRefresh))
	case *qroutonv1.Event_AssemblyProgress:
		t.emit(assemblyProgressEvent, pagejson.Marshal(payload.AssemblyProgress))
	case *qroutonv1.Event_AssemblyRequested:
		t.emit(assemblyRequestedEvent, payload.AssemblyRequested.GetTicket())
	case *qroutonv1.Event_OrgsChanged:
		t.emit(orgsChangedEvent, payload.OrgsChanged.GetOrgs())
	case *qroutonv1.Event_UiScale:
		t.emit(uiScaleEvent, int(payload.UiScale.GetScale()))
	case *qroutonv1.Event_CapabilityRequest:
		if t.capabilities != nil {
			t.capabilities.handle(event.GetSeq(), payload.CapabilityRequest)
		}
	}
}

// heldTerminal says whether this window holds a terminal, and the size it is
// drawn at. Zero columns is a daemon that does not say, or no driver yet.
type heldTerminal struct {
	Held bool `json:"held"`
	Cols int  `json:"cols"`
	Rows int  `json:"rows"`
}

func terminalEvent(kind qroutonv1.TerminalKind, conversation, tab string) string {
	if kind == qroutonv1.TerminalKind_TERMINAL_KIND_CONVERSATION {
		return conversation
	}
	return tab
}
