package core

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"path"
	"regexp"
	"slices"
	"strings"
	"unicode"
	"unicode/utf8"

	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

// StartRequest asks for a session with no form: work on Path in Repo, which the
// client saw at Commit. Context is any JSON value, handed to the agent as data.
type StartRequest struct {
	Repo    string
	Path    string
	Commit  string
	Prompt  string
	Context json.RawMessage
	// Branch, when set, replaces the generated session branch.
	Branch string
	// Name, when set, is the session's display name. The slug and branch never
	// derive from it.
	Name string
	// Via and Origin record who asked, so the browser endpoint lists only its own.
	Via    session.StartVia
	Origin string
	// Tag is an opaque caller label, stored and listed back as sent.
	Tag string
}

type StartResult struct {
	Slug   string
	Name   string
	Branch string
}

var (
	startRepoPattern   = regexp.MustCompile(`^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$`)
	startCommitPattern = regexp.MustCompile(`^[0-9a-fA-F]{7,40}$`)
)

// startPlan is everything a start settles before it queues, so a request that
// cannot succeed never waits behind a clone.
type startPlan struct {
	cfg     *config.Config
	draft   assembly.Draft
	runner  string
	profile string
	message string
	context json.RawMessage
	branch  string
	record  session.StartRecord
}

// Start assembles a session and boots its agent without showing it. The
// caller's context bounds only the wait for a turn: once running, a start runs
// on the core's context, so a caller that leaves cannot leave half a session.
func (a *Assembly) Start(ctx context.Context, req StartRequest) (StartResult, error) {
	if _, _, err := a.startable(req); err != nil {
		return StartResult{}, err
	}
	// An agent socket from an earlier start may have gone since.
	if err := environmentReady(environ.Refresh(ctx)); err != nil {
		return StartResult{}, err
	}
	plan, err := a.planStart(req)
	if err != nil {
		return StartResult{}, err
	}
	release, err := a.admit(ctx)
	if err != nil {
		return StartResult{}, err
	}
	defer release()
	return a.runStart(plan)
}

// startable is what can be told of a request without an environment.
func (a *Assembly) startable(req StartRequest) (json.RawMessage, github.Repo, error) {
	data, err := req.validate()
	if err != nil {
		return nil, github.Repo{}, err
	}
	repo, ok := a.cachedRepo(req.Repo)
	if !ok {
		return nil, github.Repo{}, fmt.Errorf("%w: %s", ErrUnknownRepository, req.Repo)
	}
	return data, repo, nil
}

func (a *Assembly) planStart(req StartRequest) (startPlan, error) {
	data, repo, err := a.startable(req)
	if err != nil {
		return startPlan{}, err
	}
	cfg := a.cfg.Snapshot()
	runner, profile, err := a.startRunner(cfg)
	if err != nil {
		return startPlan{}, err
	}
	mode, err := session.ParseMode(cfg.BrowserStart.EffectiveMode())
	if err != nil {
		return startPlan{}, err
	}
	segment := path.Base(path.Clean(req.Path))
	if segment == "." {
		segment = repo.Name
	}
	if runes := []rune(segment); len(runes) > startSegmentLimit {
		segment = string(runes[:startSegmentLimit])
	}
	generated := fmt.Sprintf(startNameFormat, segment, repo.Name)
	draft := assembly.Draft{
		Name:              generated,
		BranchDescription: fmt.Sprintf(startBranchFormat, segment),
		Description:       fmt.Sprintf(startDescriptionFormat, req.Path, req.Commit),
		Prefix:            startPrefix,
		Mode:              mode,
		Repos:             []session.RepoSelection{{Repo: repo, Role: session.RepoRoleEditing}},
	}
	if problems := assembly.Check(draft); len(problems) > 0 {
		return startPlan{}, draftProblem(problems[0])
	}
	// After Check, which wants a name that slugifies; a client's may not.
	if name := req.name(); name != "" {
		draft.Name = name
	}
	message := fmt.Sprintf(startMessageFormat, req.Prompt, req.Path, repo.ID(), req.Commit, repo.DefaultBranch)
	if data != nil {
		message += fmt.Sprintf(startContextLineFormat, path.Join(sessionpaths.ThoughtsDirName, sessionpaths.StartContextName))
	}
	return startPlan{cfg: cfg, draft: draft, runner: runner, profile: profile, message: message, context: data, branch: req.Branch,
		record: session.StartRecord{Via: req.Via, Origin: req.Origin, Path: req.Path, Commit: req.Commit, Tag: req.Tag}}, nil
}

func (r StartRequest) validate() (json.RawMessage, error) {
	if !startRepoPattern.MatchString(r.Repo) {
		return nil, invalidStart(startFieldRepo, startRuleRepo)
	}
	if !startPathLocal(r.Path) {
		return nil, invalidStart(startFieldPath, startRulePath)
	}
	if !startCommitPattern.MatchString(r.Commit) {
		return nil, invalidStart(startFieldCommit, startRuleCommit)
	}
	if strings.TrimSpace(r.Prompt) == "" || len(r.Prompt) > startPromptLimit {
		return nil, invalidStart(startFieldPrompt, startRulePrompt)
	}
	if r.Branch != "" && !session.ValidBranchName(r.Branch) {
		return nil, invalidStart(startFieldBranch, startRuleBranch)
	}
	if !startTagValid(r.Tag) {
		return nil, invalidStart(startFieldTag, startRuleTag)
	}
	if name := r.name(); len(name) > startNameLimit || !utf8.ValidString(name) || strings.ContainsFunc(name, unicode.IsControl) {
		return nil, invalidStart(startFieldName, startRuleName)
	}
	return compactStartContext(r.Context)
}

func startTagValid(tag string) bool {
	return len(tag) <= startTagLimit && utf8.ValidString(tag) && !strings.ContainsFunc(tag, unicode.IsControl)
}

func (r StartRequest) name() string {
	return strings.TrimSpace(r.Name)
}

func startPathLocal(p string) bool {
	if p == "" || len(p) > startPathLimit || path.IsAbs(p) || strings.Contains(p, `\`) || !utf8.ValidString(p) || strings.ContainsFunc(p, unicode.IsControl) {
		return false
	}
	return !slices.Contains(strings.Split(p, "/"), "..")
}

// compactStartContext answers nil for an absent or null context.
func compactStartContext(raw json.RawMessage) (json.RawMessage, error) {
	trimmed := bytes.TrimSpace(raw)
	if len(trimmed) == 0 || bytes.Equal(trimmed, []byte("null")) {
		return nil, nil
	}
	var compact bytes.Buffer
	if err := json.Compact(&compact, trimmed); err != nil {
		return nil, invalidStart(startFieldContext, startRuleContextJSON)
	}
	if compact.Len() > startContextLimit {
		return nil, invalidStart(startFieldContext, startRuleContextSize)
	}
	return compact.Bytes(), nil
}

// cachedRepo matches GitHub's case-insensitive names against the cached list.
func (a *Assembly) cachedRepo(id string) (github.Repo, bool) {
	for _, repo := range a.repos.Cached() {
		if strings.EqualFold(repo.ID(), id) {
			return repo, true
		}
	}
	return github.Repo{}, false
}

// startRunner is browserStart's runner, or the first installed runner on its
// default account.
func (a *Assembly) startRunner(cfg *config.Config) (string, string, error) {
	installed, err := a.Runners()
	if err != nil {
		return "", "", err
	}
	id, profile := cfg.BrowserStart.Runner, cfg.BrowserStart.Profile
	if id == "" {
		i := slices.IndexFunc(installed, func(r assembly.Runner) bool { return r.Profile == "" })
		if i < 0 {
			return "", "", launch.ErrNoRunnerInstalled
		}
		id = installed[i].ID
	} else if !slices.ContainsFunc(installed, func(r assembly.Runner) bool { return r.ID == id }) {
		return "", "", runnerNotInstalled(id)
	}
	if profile != "" {
		if _, ok := cfg.Profile(id, profile); !ok {
			return "", "", profileUnavailable(id, profile)
		}
	}
	return id, profile, nil
}

// admit lets one start run and startsQueued wait, and refuses the rest at once.
func (a *Assembly) admit(ctx context.Context) (func(), error) {
	done, err := a.starts.track()
	if err != nil {
		return nil, err
	}
	select {
	case a.startQueue <- struct{}{}:
	default:
		done()
		return nil, ErrStartBusy
	}
	leave := func() {
		<-a.startQueue
		done()
	}
	select {
	case a.startTurn <- struct{}{}:
	case <-ctx.Done():
		leave()
		return nil, ctx.Err()
	case <-a.startCtx.Done():
		leave()
		return nil, ErrShuttingDown
	}
	release := func() {
		<-a.startTurn
		leave()
	}
	// select picks at random among ready cases, so a caller already gone can win the turn.
	if err := ctx.Err(); err != nil {
		release()
		return nil, err
	}
	return release, nil
}

// closeStarts refuses new starts and creates, cancels the running ones and
// waits for each to return. Calling it again does nothing more.
func (a *Assembly) closeStarts() {
	a.starts.close(a.stopStarts)
	a.showing.close(nil)
}

func (a *Assembly) runStart(plan startPlan) (StartResult, error) {
	if a.startCtx.Err() != nil {
		return StartResult{}, ErrShuttingDown
	}
	draft, branch, err := a.freeDraft(plan)
	if err != nil {
		return StartResult{}, err
	}
	root, err := a.create(a.startCtx, plan.cfg, session.CreateRequest{
		Name: draft.Name, Slug: draft.Slug(), Description: draft.Description, InitialPrompt: plan.message,
		Prefix: draft.Prefix, Branch: branch, Mode: draft.Mode, Runner: plan.runner, Profile: plan.profile,
		Repos: draft.Repos, Entropy: draft.Entropy, Context: plan.context, Start: &plan.record,
	}, nil)
	if a.startCtx.Err() != nil {
		return StartResult{}, ErrShuttingDown
	}
	if err != nil {
		return StartResult{}, err
	}
	m, err := session.Load(root)
	if err != nil {
		return StartResult{}, manifestUnreadable(sessionpaths.Manifest(root), err)
	}
	if err := a.boot(root, plan.runner, plan.profile); err != nil {
		return StartResult{}, err
	}
	return StartResult{Slug: slugFor(root), Name: m.Name, Branch: m.Repos[0].Branch}, nil
}

// freeDraft rolls entropy past a slug whose session, thoughts or generated branch
// exists, since a removed session keeps the last two for a new one to inherit.
func (a *Assembly) freeDraft(plan startPlan) (assembly.Draft, string, error) {
	assembler := a.assembler
	assembler.Cfg = plan.cfg
	draft := plan.draft
	for range startAttempts {
		draft.Entropy = a.entropy()
		problems := assembler.CheckSlug(draft)
		if len(problems) > 0 && !problems[0].Taken() {
			return draft, "", draftProblem(problems[0])
		}
		if len(problems) > 0 || session.ThoughtsHeld(plan.cfg, draft.Repos, draft.Slug()) {
			continue
		}
		if plan.branch != "" {
			return draft, plan.branch, nil
		}
		branch := session.GeneratedBranch(draft.Prefix, draft.Slug())
		if !session.BranchHeld(a.startCtx, plan.cfg, draft.Repos, branch) {
			return draft, branch, nil
		}
	}
	return draft, "", ErrSessionExists
}
