package api

import (
	"strconv"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/proto"
)

type eventService struct {
	core *core.Core
	qroutonv1.UnimplementedEventServiceServer
	hub *Hub
}

// Subscribe sends its header, naming the seq it resumes after, once the queue
// is registered, so a client that waits for the header misses nothing after it.
func (e *eventService) Subscribe(req *qroutonv1.SubscribeRequest, stream grpc.ServerStreamingServer[qroutonv1.SubscribeResponse]) error {
	// A session can disappear while the client is reconnecting.
	if slug := req.GetSession(); slug != "" && e.core.Sessions.BySlug(slug) == nil {
		req = proto.CloneOf(req)
		req.Session = proto.String("")
	}
	e.hub.opensAt(clientID(stream.Context()), e.core.Settings.UIScale())
	sub, missed, resync, now := e.hub.subscribeView(clientID(stream.Context()), req)
	if sub == nil {
		return e.hub.unknown(stream.Context())
	}
	defer e.hub.unsubscribe(sub)
	e.core.Sessions.Touch()
	e.core.Dashboard.Arrived()
	e.core.Updates.Arrived()
	if err := stream.SendHeader(metadata.Pairs(SeqHeader, strconv.FormatUint(now, 10))); err != nil {
		return err
	}
	if resync != nil {
		missed = []*qroutonv1.Event{resync}
	}
	send := func(event *qroutonv1.Event) error {
		select {
		case <-sub.done:
			return sub.streamError()
		default:
			return stream.Send(&qroutonv1.SubscribeResponse{Event: event})
		}
	}
	for _, event := range missed {
		if err := send(event); err != nil {
			return err
		}
	}
	var held *qroutonv1.Event
	for {
		event := held
		if event == nil {
			select {
			case event = <-sub.queue:
			case <-sub.done:
				return sub.streamError()
			case <-stream.Context().Done():
				return nil
			}
		}
		var charge int64
		event, held, charge = mergeQueued(event, sub.queue)
		if err := send(event); err != nil {
			return err
		}
		sub.queued.Add(-charge)
		if out := event.GetTerminalOutput(); out != nil {
			e.hub.credit(sub, out)
		}
	}
}

func (s *subscriber) streamError() error {
	switch s.reason {
	case ErrSubscriberBehind:
		return status.Error(codes.ResourceExhausted, s.reason.Error())
	case ErrWorkbenchStopped:
		return ToStatus(s.reason)
	}
	return status.Error(codes.Canceled, s.reason.Error())
}

// coalesce merges the live output already queued behind first for the same
// terminal, up to the size cap, and hands back the event that stopped it.
// Events are shared between subscribers, so a merge builds a new one.
func coalesce(first *qroutonv1.Event, queue <-chan *qroutonv1.Event) (event, held *qroutonv1.Event) {
	event, held, _ = mergeQueued(first, queue)
	return event, held
}

func mergeQueued(first *qroutonv1.Event, queue <-chan *qroutonv1.Event) (event, held *qroutonv1.Event, charge int64) {
	charge = int64(proto.Size(first))
	event = first
	var merged *qroutonv1.TerminalOutput
	for mergeable(event.GetTerminalOutput()) {
		var next *qroutonv1.Event
		select {
		case next = <-queue:
		default:
			return event, nil, charge
		}
		a, b := event.GetTerminalOutput(), next.GetTerminalOutput()
		if !mergeable(b) || b.GetTerminalId() != a.GetTerminalId() || b.GetLifetime() != a.GetLifetime() || b.GetOffset() != a.GetOffset()+uint64(len(a.GetData())) ||
			len(a.GetData())+len(b.GetData()) > coalesceLimit {
			return event, next, charge
		}
		if merged == nil {
			merged = proto.Clone(a).(*qroutonv1.TerminalOutput)
		}
		charge += int64(proto.Size(next))
		merged.Data = append(merged.Data, b.GetData()...)
		event = &qroutonv1.Event{Seq: next.GetSeq(), Payload: &qroutonv1.Event_TerminalOutput{TerminalOutput: merged}}
	}
	return event, nil, charge
}

// mergeable is live output: a replay, a jump or an exit marks a boundary the
// window draws, and an empty chunk asks for an answer of its own.
func mergeable(out *qroutonv1.TerminalOutput) bool {
	return len(out.GetData()) > 0 && !out.GetReplay() && !out.GetReset_() && out.ExitCode == nil
}
