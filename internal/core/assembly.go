package core

import (
	"context"
	"log"
	"net/http"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/ticket"
)

type Assembly struct {
	cfg       *config.Config
	repos     *Repositories
	sessions  *Sessions
	events    Events
	assembler assembly.Assembler
	runners   func() ([]assembly.Runner, error)
	offers    assembly.Offers
	fetch     func(ctx context.Context, url string) (ticket.Ticket, error)
	create    func(context.Context, *config.Config, session.CreateRequest, session.ProgressFunc) (string, error)
	entropy   func() string
	started   startedSources
	// boot starts a created session's agent without showing it.
	boot func(root, runnerID, profileID string) error

	startCtx   context.Context
	stopStarts context.CancelFunc
	startQueue chan struct{}
	startTurn  chan struct{}
	// starts counts the starts and creates running on startCtx.
	starts tracker
	// showing counts the sessions that a ticket will show once it can.
	showing tracker
}

func newAssembly(ctx context.Context, cfg *config.Config, repos *Repositories, reg *Sessions, events Events,
	signal func(string), runners func() ([]assembly.Runner, error)) *Assembly {
	startCtx, stopStarts := context.WithCancel(ctx)
	return &Assembly{cfg: cfg, repos: repos, sessions: reg, events: events,
		assembler: assembly.Assembler{Cfg: cfg, Signal: signal}, runners: runners, fetch: fetchTicket,
		create: session.Create, entropy: session.NewEntropy, startCtx: startCtx, stopStarts: stopStarts,
		startQueue: make(chan struct{}, startsQueued+1), startTurn: make(chan struct{}, 1)}
}

func fetchTicket(ctx context.Context, url string) (ticket.Ticket, error) {
	return ticket.Fetch(ctx, http.DefaultClient, url)
}

func (a *Assembly) Prefixes() []string { return assembly.Prefixes() }

func (a *Assembly) Runners() ([]assembly.Runner, error) {
	if a.runners == nil {
		return nil, ErrNoAgentCommand
	}
	all, err := a.runners()
	if err != nil {
		return nil, err
	}
	return assembly.Installed(all), nil
}

func (a *Assembly) Check(in *qroutonv1.DraftInput) []assembly.Problem {
	return assembly.Check(a.draft(in))
}

func (a *Assembly) CheckSlug(in *qroutonv1.DraftInput) []assembly.Problem {
	assembler := a.assembler
	assembler.Cfg = a.cfg.Snapshot()
	return assembler.CheckSlug(a.draft(in))
}

func (a *Assembly) Preview(in *qroutonv1.DraftInput) string { return assembly.Preview(a.draft(in)) }

// Fetch loads a ticket's fields for the form. It writes nothing, so its
// caller's context bounds it.
func (a *Assembly) Fetch(ctx context.Context, url string) (*qroutonv1.TicketFields, error) {
	if err := environmentReady(environ.Settle(ctx)); err != nil {
		return nil, err
	}
	ctx, cancel := context.WithTimeout(ctx, ticketFetchTimeout)
	defer cancel()
	loaded, err := a.fetch(ctx, url)
	if err != nil {
		return nil, err
	}
	return &qroutonv1.TicketFields{Title: loaded.Title, Body: loaded.Body,
		BranchDescription: assembly.SuggestBranchDescription(loaded.Title)}, nil
}

func (a *Assembly) Pending() string { return a.offers.Pending().Ticket }

// pendingTicket supplies the full external request to a replacement workbench.
// The prompt stays out of the frontend seed and is carried only to session
// creation, where the runner consumes it once.
func (a *Assembly) pendingTicket() (string, string) {
	pending := a.offers.Pending()
	return pending.Ticket, pending.Prompt
}

func (a *Assembly) Begin() *qroutonv1.AssemblySeed {
	claim := a.offers.Begin()
	return &qroutonv1.AssemblySeed{Ticket: claim.Seed.Ticket, Entropy: claim.Entropy, Generation: int32(claim.Generation)}
}

func (a *Assembly) End(generation uint64) { a.offers.End(generation) }

// offer routes an externally opened ticket: to the session that already holds
// it, or into the overlay's queue for a session that does not exist yet.
func (a *Assembly) offer(raw, prompt string) (string, error) {
	return a.offerTo(raw, prompt, a.showSoon)
}

// showSoon does not wait for an environment, because the launch that offers a
// ticket keeps every other launch, and a stop, waiting for its answer.
func (a *Assembly) showSoon(slug string) error {
	if environ.Settled() {
		return a.sessions.Show(slug)
	}
	return a.showing.Go(func() {
		if err := a.sessions.Show(slug); err != nil {
			log.Printf(ticketShowLogFormat, slug, err)
		}
	})
}

func (a *Assembly) OfferFor(raw, prompt string, view SessionView) (string, error) {
	return a.offerTo(raw, prompt, func(slug string) error { return a.sessions.ShowFor(slug, view) })
}

func (a *Assembly) offerTo(raw, prompt string, show func(slug string) error) (string, error) {
	canonical, err := ticket.Canonical(raw)
	if err != nil {
		return "", err
	}
	if outcome, err := a.offers.Held(canonical); outcome != "" || err != nil {
		return outcome, err
	}
	if a.cfg == nil || a.sessions == nil {
		return "", ErrNoConfig
	}
	preferred, found, err := assembly.SessionFor(a.cfg.Snapshot(), canonical)
	if err != nil {
		return "", err
	}
	if found {
		if err := show(preferred.Slug); err != nil {
			return "", err
		}
		return assembly.OutcomeExisting, nil
	}
	outcome, taken, err := a.offers.Take(assembly.Seed{Ticket: canonical, Prompt: prompt})
	if err != nil {
		return "", err
	}
	if taken && a.events != nil {
		a.events.AssemblyRequested(canonical, a.Pending)
	}
	return outcome, nil
}

// Create clones on the core's context, beside the starts, so Close cancels it
// first rather than waiting out the clone.
func (a *Assembly) Create(in *qroutonv1.DraftInput) error { return a.CreateFor(in, nil, a.Prompt()) }

func (a *Assembly) Prompt() string { return a.offers.Prompt() }

func (a *Assembly) CreateFor(in *qroutonv1.DraftInput, view SessionView, prompt string) error {
	// Cloning can need an agent socket that only the user's shell names.
	if err := settled(); err != nil {
		return err
	}
	release, err := a.starts.track()
	if err != nil {
		return err
	}
	defer release()
	cfg := a.cfg.Snapshot()
	draft := a.draft(in)
	if draft.Entropy == "" {
		draft.Entropy = session.NewEntropy()
	}
	if problems := assembly.Check(draft); len(problems) > 0 {
		return draftRefused(problems[0])
	}
	if in.GetProfile() != "" {
		if _, ok := cfg.Profile(in.GetRunner(), in.GetProfile()); !ok {
			return missingProfile(in.GetRunner(), in.GetProfile())
		}
	}
	assembler := a.assembler
	assembler.Cfg = cfg
	if problems := assembler.CheckSlug(draft); len(problems) > 0 {
		return draftRefused(problems[0])
	}
	mode, err := session.ParseMode(in.GetMode())
	if err != nil {
		return err
	}
	slug := draft.Slug()
	root, err := session.Create(a.startCtx, cfg, session.CreateRequest{
		Name: draft.Name, Slug: slug, Description: draft.Description, Ticket: draft.Ticket,
		InitialPrompt: prompt, Prefix: draft.Prefix, Mode: mode, Runner: in.GetRunner(), Profile: in.GetProfile(),
		Repos: draft.Repos, Entropy: draft.Entropy,
	}, progressTo(a.events, slug))
	if a.startCtx.Err() != nil {
		return ErrShuttingDown
	}
	if err != nil {
		return err
	}
	return a.sessions.adopt(root, in.GetRunner(), in.GetProfile(), false, view)
}

func (a *Assembly) draft(in *qroutonv1.DraftInput) assembly.Draft {
	return assembly.Draft{AllowEmpty: len(in.GetRepos()) == 0 && in.GetMode() != "", Name: in.GetName(), BranchDescription: in.GetBranchDescription(), Entropy: in.GetEntropy(),
		Description: in.GetDescription(), Ticket: in.GetTicket(), Prefix: in.GetPrefix(),
		Mode: session.SessionMode(in.GetMode()), Repos: a.repos.Select(in.GetRepos())}
}
