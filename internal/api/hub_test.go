package api

import (
	"context"
	"strconv"
	"strings"
	"testing"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/status"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/metadata"
	grpcstatus "google.golang.org/grpc/status"
	"google.golang.org/protobuf/proto"
)

type subscription struct {
	t      *testing.T
	stream interface {
		Recv() (*qroutonv1.SubscribeResponse, error)
	}
}

func subscribeAfter(t *testing.T, p *InProcess, after uint64) subscription {
	t.Helper()
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(cancel)
	stream, err := qroutonv1.NewEventServiceClient(hello(t, p)).Subscribe(ctx, &qroutonv1.SubscribeRequest{AfterSeq: after})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := stream.Header(); err != nil {
		t.Fatal(err)
	}
	return subscription{t: t, stream: stream}
}

func (s subscription) next() *qroutonv1.Event {
	s.t.Helper()
	resp, err := s.stream.Recv()
	if err != nil {
		s.t.Fatal(err)
	}
	return resp.GetEvent()
}

// served serves a hub only the test publishes to: the core's own loops publish
// whenever they like, so they get a hub of their own nobody subscribes to.
func served(t *testing.T) (*InProcess, *Hub) {
	t.Helper()
	hub := NewHub()
	return serveHub(t, newFakeOllama(), NewHub(), hub), hub
}

// Catches a hub that reorders events or numbers them out of sequence, which
// would let a later chrome state be overwritten by an earlier one.
func TestTheHubDeliversEventsInOrderWithRisingSeq(t *testing.T) {
	p, hub := served(t)
	sub := subscribeAfter(t, p, 0)
	for scale := 80; scale <= 120; scale += 10 {
		hub.UIScale(scale)
	}
	var last uint64
	for want := 80; want <= 120; want += 10 {
		event := sub.next()
		if got := int(event.GetUiScale().GetScale()); got != want || event.GetSeq() <= last {
			t.Fatalf("event %d carried scale %d after seq %d, want scale %d", event.GetSeq(), got, last, want)
		}
		last = event.GetSeq()
	}
}

// Catches a resubscribe that loses or repeats events still in the backlog,
// and one that replays terminal output, which resumes by offset instead.
func TestAResubscribeResumesFromTheBacklog(t *testing.T) {
	p, hub := served(t)
	first := subscribeAfter(t, p, 0)
	hub.AssemblyRequested("one", nil)
	seen := first.next().GetSeq()
	hub.AssemblyRequested("two", nil)
	hub.TerminalOutput(core.TerminalTab, "window-1", core.Output{Data: []byte("x")})
	hub.AssemblyRequested("three", nil)

	resumed := subscribeAfter(t, p, seen)
	for _, want := range []string{"two", "three"} {
		if got := resumed.next().GetAssemblyRequested().GetTicket(); got != want {
			t.Fatalf("resumed with %q, want %q", got, want)
		}
	}
	hub.AssemblyRequested("four", nil)
	if got := resumed.next().GetAssemblyRequested().GetTicket(); got != "four" {
		t.Fatalf("after the backlog came %q, want the live event", got)
	}
}

// Catches a resume from past the backlog that carries on as if nothing were
// lost, leaving the client with a stale picture and no reason to snapshot.
func TestAResubscribePastTheBacklogResyncsFirst(t *testing.T) {
	p, hub := served(t)
	for range backlogSize + 2 {
		hub.AssemblyRequested("old", nil)
	}
	sub := subscribeAfter(t, p, 1)
	if sub.next().GetResync() == nil {
		t.Fatal("a resume from an evicted seq did not start with Resync")
	}
	hub.AssemblyRequested("live", nil)
	if got := sub.next().GetAssemblyRequested().GetTicket(); got != "live" {
		t.Fatalf("after Resync came %q, want the live event", got)
	}
}

// Catches a subscriber that falls behind and either blocks the core or
// silently loses events instead of being told to resubscribe.
func TestAnOverflowingSubscriberEndsWithResourceExhausted(t *testing.T) {
	p, hub := served(t)
	sub := subscribeAfter(t, p, 0)
	// The transport buffers some of the flood before the queue starts filling.
	for range 8 * queueSize {
		hub.AssemblyRequested("flood", nil)
	}
	for {
		_, err := sub.stream.Recv()
		if err == nil {
			continue
		}
		if grpcstatus.Code(err) != codes.ResourceExhausted {
			t.Fatalf("the stream ended with %v, want ResourceExhausted", err)
		}
		return
	}
}

// Catches an event holding invalid UTF-8 in any string, which proto refuses to
// marshal: it would end the stream, and the resume would hit it again.
func TestAnEventWithInvalidUTF8CrossesTheStream(t *testing.T) {
	p, hub := served(t)
	sub := subscribeAfter(t, p, 0)
	hub.Chrome(status.Fields{Documents: []status.Document{{Name: "bad\xffname"}}, Branch: "main\xfe"})
	hub.AssemblyRequested("after", nil)
	chrome := sub.next().GetChrome()
	if chrome.GetBranch() != "main\uFFFD" || chrome.GetDocuments()[0].GetName() != "bad\uFFFDname" {
		t.Fatalf("the chrome arrived as %q and %q", chrome.GetBranch(), chrome.GetDocuments()[0].GetName())
	}
	if got := sub.next().GetAssemblyRequested().GetTicket(); got != "after" {
		t.Fatalf("the stream carried %q after it", got)
	}
}

// Catches a repair that walks a map field as a message, which panics on the
// dashboard's sessions and leaves an invalid slug or title to end the stream.
func TestADashboardWithInvalidUTF8CrossesTheStream(t *testing.T) {
	p, hub := served(t)
	sub := subscribeAfter(t, p, 0)
	hub.Dashboard(core.DashboardStatus{Sessions: map[string]core.DashboardSession{
		"slug\xff": {PullRequests: []status.PullRequest{{Title: "fix\xfe"}}},
	}})
	sessions := sub.next().GetDashboard().GetSessions()
	got, ok := sessions["slug\uFFFD"]
	if !ok || len(sessions) != 1 || got.GetPullRequests()[0].GetTitle() != "fix\uFFFD" {
		t.Fatalf("the dashboard arrived as %v", sessions)
	}
}

// Catches a backlog bounded only by count, which a run of large documents
// would grow by every one of them.
func TestTheBacklogStaysWithinItsByteBudget(t *testing.T) {
	hub := NewHub()
	big := strings.Repeat("x", backlogBytes/4)
	for range 8 {
		hub.WindowContent("window-1", core.Document{Text: big})
	}
	if hub.held > backlogBytes || len(hub.backlog) > 4 {
		t.Fatalf("the backlog holds %d events and %d bytes", len(hub.backlog), hub.held)
	}
}

func output(id string, offset uint64, data string) *qroutonv1.Event {
	return terminalOutput(core.TerminalTab, id, core.Output{Data: []byte(data), Offset: offset})
}

// Catches a sender that merges two terminals' output, merges across a gap or a
// replay, or changes the events other subscribers share.
func TestCoalesceMergesQueuedOutputForOneTerminalOnly(t *testing.T) {
	first := output("window-1", 0, "ab")
	queue := make(chan *qroutonv1.Event, 8)
	queue <- output("window-1", 2, "cd")
	queue <- output("window-1", 4, "ef")
	queue <- output("window-2", 6, "zz")
	queue <- output("window-1", 8, "gh")

	merged, held := coalesce(first, queue)
	if got := string(merged.GetTerminalOutput().GetData()); got != "abcdef" || merged.GetTerminalOutput().GetOffset() != 0 {
		t.Fatalf("merged %q at %d, want abcdef at 0", got, merged.GetTerminalOutput().GetOffset())
	}
	if held.GetTerminalOutput().GetTerminalId() != "window-2" {
		t.Fatalf("held %v, want the other terminal's output", held)
	}
	if string(first.GetTerminalOutput().GetData()) != "ab" {
		t.Fatal("the merge changed an event other subscribers share")
	}
	again, _ := coalesce(held, queue)
	if string(again.GetTerminalOutput().GetData()) != "zz" {
		t.Fatalf("window-2 merged into %q", again.GetTerminalOutput().GetData())
	}

	gap := make(chan *qroutonv1.Event, 2)
	gap <- output("window-1", 9, "late")
	if _, held := coalesce(output("window-1", 0, "ab"), gap); held == nil {
		t.Fatal("output across a gap in offsets was merged")
	}
	exited := make(chan *qroutonv1.Event, 2)
	exit := output("window-1", 2, "cd")
	code := int32(0)
	exit.GetTerminalOutput().ExitCode = &code
	exited <- exit
	if _, held := coalesce(output("window-1", 0, "ab"), exited); held == nil {
		t.Fatal("output carrying an exit code was merged")
	}
	full := make(chan *qroutonv1.Event, 2)
	full <- output("window-1", coalesceLimit, "y")
	if _, held := coalesce(output("window-1", 0, strings.Repeat("x", coalesceLimit)), full); held == nil {
		t.Fatal("a merge grew past the size cap")
	}
	replay := make(chan *qroutonv1.Event, 2)
	replayed := output("window-1", 2, "cd")
	replayed.GetTerminalOutput().Replay = true
	replay <- replayed
	if _, held := coalesce(output("window-1", 0, "ab"), replay); held == nil {
		t.Fatal("a replay was merged into live output")
	}
}

// Catches a replay broadcast to every client, which would repaint a terminal a
// second client already shows.
func TestAReplayReachesOnlyTheClientThatAttached(t *testing.T) {
	p, hub := served(t)
	attaching := hello(t, p)
	other := subscribeAfter(t, p, 0)
	ctx := context.Background()
	stream, err := qroutonv1.NewEventServiceClient(attaching).Subscribe(ctx, &qroutonv1.SubscribeRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := stream.Header(); err != nil {
		t.Fatal(err)
	}
	id := clientOf(t, attaching)
	hub.deliver(id, output("window-1", 0, "replayed"))
	hub.AssemblyRequested("after", nil)
	resp, err := stream.Recv()
	if err != nil || string(resp.GetEvent().GetTerminalOutput().GetData()) != "replayed" {
		t.Fatalf("the attaching client got %v, %v", resp, err)
	}
	if got := other.next(); got.GetAssemblyRequested().GetTicket() != "after" {
		t.Fatalf("another client got %v before the broadcast", got)
	}
}

// Catches a stream that does not say where it starts, which leaves a client
// whose first stream ends before any event resubscribing from now and losing
// what came between.
func TestSubscribeNamesTheSeqItResumesAfter(t *testing.T) {
	p, hub := served(t)
	watching := subscribeAfter(t, p, 0)
	hub.AssemblyRequested("two", nil)
	var two uint64
	for two == 0 {
		if event := watching.next(); event.GetAssemblyRequested().GetTicket() == "two" {
			two = event.GetSeq()
		}
	}
	stream, err := qroutonv1.NewEventServiceClient(hello(t, p)).Subscribe(context.Background(), &qroutonv1.SubscribeRequest{})
	if err != nil {
		t.Fatal(err)
	}
	header, err := stream.Header()
	if err != nil {
		t.Fatal(err)
	}
	got := header.Get(SeqHeader)
	if len(got) != 1 {
		t.Fatalf("the stream's header named seq %v", got)
	}
	if seq, err := strconv.ParseUint(got[0], 10, 64); err != nil || seq < two {
		t.Fatalf("the stream's header named seq %v, before the event at %d it cannot carry", got, two)
	}
}

func TestOnlyOneWindowReceivesAnOfferAndDisconnectPassesItOn(t *testing.T) {
	h := NewHub()
	window := func() *subscriber {
		sub, _, _, _ := h.subscribe(h.add(client{capabilities: []string{string(core.CapabilityWindow)}}), 0)
		return sub
	}
	first, second := window(), window()
	observer, _, _, _ := h.subscribe(h.add(client{}), 0)
	h.AssemblyRequested("ticket", func() string { return "ticket" })
	if len(observer.queue) != 0 || len(first.queue) != 0 || len(second.queue) != 1 {
		t.Fatal("offer must reach the newest window alone")
	}
	h.unsubscribe(second)
	if len(first.queue) != 1 || (<-first.queue).GetAssemblyRequested().GetTicket() != "ticket" {
		t.Fatal("lost the pending offer")
	}
}

func TestAnOfferWithoutAWindowNeverReplaysAndALateCallbackCannotReopenADraft(t *testing.T) {
	h := NewHub()
	observer, _, _, _ := h.subscribe(h.add(client{}), 0)
	h.AssemblyRequested("ticket", func() string { return "ticket" })
	if len(observer.queue) != 0 || len(h.backlog) != 0 {
		t.Fatal("pending ticket was broadcast")
	}
	sub, _, _, _ := h.subscribe(h.add(client{capabilities: []string{string(core.CapabilityWindow)}}), 0)
	h.AssemblyRequested("ticket", func() string { return "" })
	if len(sub.queue) != 0 {
		t.Fatal("already claimed ticket arrived after Begin")
	}
}

func TestDraftOwnerDisconnectRequiresANewGenerationAndRejectsLateCreateAndEnd(t *testing.T) {
	h := NewHub()
	service := &assemblyService{hub: h, assembly: &core.Assembly{}}
	connect := func() (context.Context, *subscriber) {
		id := h.add(client{capabilities: []string{string(core.CapabilityWindow)}})
		sub, _, _, _ := h.subscribe(id, 0)
		return metadata.NewIncomingContext(t.Context(), metadata.Pairs(ClientHeader, id)), sub
	}
	one, first := connect()
	two, _ := connect()
	old, err := service.Begin(one, nil)
	if err != nil {
		t.Fatal(err)
	}
	h.unsubscribe(first)
	fresh, err := service.Begin(two, nil)
	if err != nil || fresh.Seed.Generation == old.Seed.Generation || fresh.Seed.Entropy != old.Seed.Entropy {
		t.Fatalf("reclaim %v %v", fresh, err)
	}
	for _, ctx := range []context.Context{one, two} {
		_, _ = service.End(ctx, &qroutonv1.AssemblyServiceEndRequest{Generation: uint64(old.Seed.Generation)})
	}
	_, _ = service.End(one, &qroutonv1.AssemblyServiceEndRequest{Generation: uint64(fresh.Seed.Generation)})
	if _, err := service.Begin(one, nil); err != ErrOtherDraft {
		t.Fatalf("old owner took over: %v", err)
	}
	for _, tc := range []struct {
		ctx     context.Context
		entropy string
	}{{one, old.Seed.Entropy}, {two, "other"}} {
		if _, err := service.Create(tc.ctx, &qroutonv1.AssemblyServiceCreateRequest{Draft: &qroutonv1.DraftInput{Entropy: tc.entropy}}); err != ErrOtherDraft {
			t.Fatalf("stale create: %v", err)
		}
	}
	_, _ = service.End(two, &qroutonv1.AssemblyServiceEndRequest{Generation: uint64(fresh.Seed.Generation)})
	if _, err := service.Create(one, &qroutonv1.AssemblyServiceCreateRequest{Draft: &qroutonv1.DraftInput{Entropy: old.Seed.Entropy}}); err != ErrOtherDraft {
		t.Fatal("ended claim was reused")
	}
}

func TestCancellingAReofferedTicketBeforeReclaimLetsTheNextTicketThrough(t *testing.T) {
	h := NewHub()
	p := serveHub(t, newFakeOllama(), h, h)
	service := &assemblyService{hub: h, assembly: p.core.Assembly}
	id := h.add(client{capabilities: []string{string(core.CapabilityWindow)}})
	ctx := metadata.NewIncomingContext(t.Context(), metadata.Pairs(ClientHeader, id))
	sub, _, _, _ := h.subscribe(id, 0)
	if _, err := p.core.Offer("DEV-42", "first"); err != nil {
		t.Fatal(err)
	}
	first, err := service.Begin(ctx, nil)
	if err != nil {
		t.Fatal(err)
	}
	h.unsubscribe(sub)
	h.subscribe(id, 0)
	pending, err := service.Pending(ctx, nil)
	if err != nil || pending.GetTicket() != first.GetSeed().GetTicket() || pending.GetTicket() == "" {
		t.Fatalf("reconnected: %v, %v", pending, err)
	}
	end := func(generation int32) {
		_, err := service.End(ctx, &qroutonv1.AssemblyServiceEndRequest{Generation: uint64(generation)})
		if err != nil {
			t.Fatal(err)
		}
	}
	end(first.Seed.Generation - 1)
	if _, err := p.core.Offer("DEV-43", "second"); err == nil {
		t.Fatal("stale End released the draft")
	}
	end(first.Seed.Generation)
	if _, err := p.core.Offer("DEV-43", "second"); err != nil {
		t.Fatal(err)
	}
	next, err := service.Begin(ctx, nil)
	if err != nil || next.GetSeed().GetTicket() != "https://linear.app/issue/DEV-43" || service.assembly.Prompt() != "second" {
		t.Fatalf("after Cancel: %v, %v", next, err)
	}
}

// Catches a repair that writes into the slice the core still holds, which races
// the core and rewrites its own copy.
func TestRepairingAReplyLeavesTheCoresOwnSliceAlone(t *testing.T) {
	tells := []string{"fine", "bad \xff"}
	doc := core.Document{Text: "text \xfe", Tells: tells}
	reply, err := validReplies(context.Background(), nil, &grpc.UnaryServerInfo{}, func(context.Context, any) (any, error) {
		return &qroutonv1.WindowServiceContentResponse{Document: document(doc)}, nil
	})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := proto.Marshal(reply.(proto.Message)); err != nil {
		t.Fatalf("the repaired reply cannot cross the wire: %v", err)
	}
	if tells[1] != "bad \xff" {
		t.Fatalf("the repair rewrote the core's own slice to %q", tells[1])
	}
}
