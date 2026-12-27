package api

import (
	"context"
	"slices"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

type assemblyService struct {
	hub *Hub
	qroutonv1.UnimplementedAssemblyServiceServer
	assembly *core.Assembly
}

func (a *assemblyService) Prefixes(context.Context, *qroutonv1.AssemblyServicePrefixesRequest) (*qroutonv1.AssemblyServicePrefixesResponse, error) {
	return &qroutonv1.AssemblyServicePrefixesResponse{Prefixes: a.assembly.Prefixes()}, nil
}

func (a *assemblyService) Runners(context.Context, *qroutonv1.AssemblyServiceRunnersRequest) (*qroutonv1.AssemblyServiceRunnersResponse, error) {
	runners, err := a.assembly.Runners()
	if err != nil {
		return nil, err
	}
	return &qroutonv1.AssemblyServiceRunnersResponse{Runners: each(runners, runner)}, nil
}

func (a *assemblyService) Check(_ context.Context, req *qroutonv1.AssemblyServiceCheckRequest) (*qroutonv1.AssemblyServiceCheckResponse, error) {
	return &qroutonv1.AssemblyServiceCheckResponse{Problems: each(a.assembly.Check(req.GetDraft()), draftProblem)}, nil
}

func (a *assemblyService) CheckSlug(_ context.Context, req *qroutonv1.AssemblyServiceCheckSlugRequest) (*qroutonv1.AssemblyServiceCheckSlugResponse, error) {
	return &qroutonv1.AssemblyServiceCheckSlugResponse{Problems: each(a.assembly.CheckSlug(req.GetDraft()), draftProblem)}, nil
}

func (a *assemblyService) Preview(_ context.Context, req *qroutonv1.AssemblyServicePreviewRequest) (*qroutonv1.AssemblyServicePreviewResponse, error) {
	return &qroutonv1.AssemblyServicePreviewResponse{Branch: a.assembly.Preview(req.GetDraft())}, nil
}

func (a *assemblyService) Fetch(ctx context.Context, req *qroutonv1.AssemblyServiceFetchRequest) (*qroutonv1.AssemblyServiceFetchResponse, error) {
	ticket, err := a.assembly.Fetch(ctx, req.GetUrl())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.AssemblyServiceFetchResponse{Ticket: ticket}, nil
}

func (a *assemblyService) Pending(ctx context.Context, _ *qroutonv1.AssemblyServicePendingRequest) (*qroutonv1.AssemblyServicePendingResponse, error) {
	h := a.hub
	h.mu.Lock()
	defer h.mu.Unlock()
	ticket := h.offerTicket
	if ticket == "" {
		ticket = a.assembly.Pending()
	}
	if ticket != "" {
		if window := h.offerWindowLocked(); window != "" && window != clientID(ctx) {
			ticket = ""
		}
	}
	return &qroutonv1.AssemblyServicePendingResponse{Ticket: ticket}, nil
}

func (a *assemblyService) Begin(ctx context.Context, _ *qroutonv1.AssemblyServiceBeginRequest) (*qroutonv1.AssemblyServiceBeginResponse, error) {
	h := a.hub
	h.mu.Lock()
	defer h.mu.Unlock()
	if h.creating {
		return nil, ErrOtherDraft
	}
	if h.offerTicket != "" || a.assembly.Pending() != "" {
		if window := h.offerWindowLocked(); window != "" && window != clientID(ctx) {
			return nil, ErrOtherDraft
		}
	}
	if h.draftWindow != "" && h.draftWindow != clientID(ctx) && h.subs[h.draftWindow] != nil {
		return nil, ErrOtherDraft
	}
	seed := a.assembly.Begin()
	h.draftWindow, h.draft, h.endDraft = clientID(ctx), seed, a.assembly.End
	h.offerTicket, h.offerWindow = "", ""
	return &qroutonv1.AssemblyServiceBeginResponse{Seed: seed}, nil
}

func (a *assemblyService) End(ctx context.Context, req *qroutonv1.AssemblyServiceEndRequest) (*qroutonv1.AssemblyServiceEndResponse, error) {
	a.hub.mu.Lock()
	defer a.hub.mu.Unlock()
	h := a.hub
	if h.draft == nil {
		a.assembly.End(req.GetGeneration())
	} else if !h.creating && uint64(h.draft.Generation) == req.GetGeneration() {
		owner := h.draftWindow
		if owner == "" && h.offerTicket != "" {
			owner = h.offerWindowLocked()
		}
		if owner != "" && owner == clientID(ctx) {
			h.finishDraftLocked()
		}
	}
	return &qroutonv1.AssemblyServiceEndResponse{}, nil
}

// Create ignores its caller's context: a clone runs on the core's, and Close
// cancels it before it waits for this handler.
func (a *assemblyService) Create(ctx context.Context, req *qroutonv1.AssemblyServiceCreateRequest) (*qroutonv1.AssemblyServiceCreateResponse, error) {
	h, in := a.hub, req.GetDraft()
	h.mu.Lock()
	if h.draft == nil || h.creating || h.draftWindow != clientID(ctx) || h.draft.Entropy != in.GetEntropy() {
		h.mu.Unlock()
		return nil, ErrOtherDraft
	}
	h.creating = true
	var prompt string
	if h.draft.Ticket == in.GetTicket() {
		prompt = a.assembly.Prompt()
	}
	h.mu.Unlock()
	err := a.assembly.CreateFor(in, h.present(ctx), prompt)
	h.mu.Lock()
	defer h.mu.Unlock()
	h.creating = false
	if err == nil {
		h.finishDraftLocked()
	} else if h.subs[h.draftWindow] == nil {
		h.recoverDraftLocked()
	}
	return &qroutonv1.AssemblyServiceCreateResponse{}, err
}

func (h *Hub) finishDraftLocked() {
	h.endDraft(uint64(h.draft.Generation))
	h.offerTicket, h.offerWindow = "", ""
	h.draftWindow, h.draft, h.endDraft = "", nil, nil
}

func (h *Hub) recoverDraftLocked() {
	if h.draft.Ticket == "" {
		h.finishDraftLocked()
		return
	}
	h.draftWindow = ""
	h.offerLocked(h.draft.Ticket)
}

func (h *Hub) offerWindowLocked() string {
	if h.subs[h.offerWindow] != nil {
		return h.offerWindow
	}
	h.offerWindow = ""
	for id, sub := range h.subs {
		if slices.Contains(sub.capabilities, string(core.CapabilityWindow)) && (h.offerWindow == "" || h.byID[id].hello > h.byID[h.offerWindow].hello) {
			h.offerWindow = id
		}
	}
	return h.offerWindow
}

func (h *Hub) offerLocked(ticket string) {
	h.offerTicket = ticket
	id := h.offerWindowLocked()
	if id != "" {
		h.deliverLocked(h.subs[id], ticketEvent(ticket))
	}
}

func ticketEvent(ticket string) *qroutonv1.Event {
	return &qroutonv1.Event{Payload: &qroutonv1.Event_AssemblyRequested{AssemblyRequested: &qroutonv1.AssemblyRequested{Ticket: ticket}}}
}
