package desktop

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"sync/atomic"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/api/pagejson"
	"github.com/kieranajp/qrouton/internal/core"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/proto"
)

type Ollama struct{ ollama qroutonv1.OllamaServiceClient }

func (o *Ollama) Check() (json.RawMessage, error) {
	resp, err := o.ollama.Check(context.Background(), &qroutonv1.CheckRequest{})
	if err != nil {
		return nil, api.FromStatus(err)
	}
	return pagejson.Marshal(resp.GetStatus()), nil
}

func (o *Ollama) Pull() error {
	_, err := o.ollama.Pull(context.Background(), &qroutonv1.PullRequest{})
	return api.FromStatus(err)
}

func (o *Ollama) CancelPull() error {
	_, err := o.ollama.CancelPull(context.Background(), &qroutonv1.CancelPullRequest{})
	return api.FromStatus(err)
}

// pageReply is a reply's message as the page reads it, or the core's refusal.
func pageReply(m proto.Message, err error) (json.RawMessage, error) {
	if err != nil {
		return nil, api.FromStatus(err)
	}
	return pagejson.Marshal(m), nil
}

// pageList is a reply's repeated field as the bare array the page reads.
func pageList[M proto.Message](items []M, err error) (json.RawMessage, error) {
	if err != nil {
		return nil, api.FromStatus(err)
	}
	return pagejson.List(items), nil
}

// pageInput parses what the page sent into m, refusing a key the schema lacks.
func pageInput[M proto.Message](in json.RawMessage, m M) (M, error) {
	if err := pagejson.Unmarshal(in, m); err != nil {
		var zero M
		return zero, err
	}
	return m, nil
}

type Dashboard struct {
	dashboard qroutonv1.DashboardServiceClient
}

func (d *Dashboard) Snapshot() (json.RawMessage, error) {
	resp, err := d.dashboard.Snapshot(context.Background(), &qroutonv1.DashboardServiceSnapshotRequest{})
	return pageReply(resp.GetStatus(), err)
}

func (d *Dashboard) Refresh() error {
	_, err := d.dashboard.Refresh(context.Background(), &qroutonv1.DashboardServiceRefreshRequest{})
	return api.FromStatus(err)
}

type Sessions struct {
	sessions qroutonv1.SessionServiceClient
}

func (s *Sessions) Show(slug string) error {
	_, err := s.sessions.Show(context.Background(), &qroutonv1.SessionServiceShowRequest{Slug: slug})
	return api.FromStatus(err)
}

func (s *Sessions) Reload(slug string) error {
	_, err := s.sessions.Reload(context.Background(), &qroutonv1.SessionServiceReloadRequest{Slug: slug})
	return api.FromStatus(err)
}

func (s *Sessions) Unload(slug string) error {
	_, err := s.sessions.Unload(context.Background(), &qroutonv1.SessionServiceUnloadRequest{Slug: slug})
	return api.FromStatus(err)
}

func (s *Sessions) ShowDashboard() error {
	_, err := s.sessions.ShowDashboard(context.Background(), &qroutonv1.SessionServiceShowDashboardRequest{})
	return api.FromStatus(err)
}

func (s *Sessions) SwitchProfile(slug, profile string) error {
	_, err := s.sessions.SwitchProfile(context.Background(), &qroutonv1.SessionServiceSwitchProfileRequest{Slug: slug, Profile: profile})
	return api.FromStatus(err)
}

func (s *Sessions) Reorder(slug, targetSlug string) error {
	_, err := s.sessions.Reorder(context.Background(), &qroutonv1.SessionServiceReorderRequest{Slug: slug, TargetSlug: targetSlug})
	return api.FromStatus(err)
}

func (s *Sessions) CycleSticker(slug string) (string, error) {
	resp, err := s.sessions.CycleSticker(context.Background(), &qroutonv1.SessionServiceCycleStickerRequest{Slug: slug})
	return resp.GetSticker(), api.FromStatus(err)
}

func (s *Sessions) Reveal(slug string) error {
	_, err := s.sessions.Reveal(context.Background(), &qroutonv1.SessionServiceRevealRequest{Slug: slug})
	return api.FromStatus(err)
}

func (s *Sessions) RevealPath(slug, path string) error {
	_, err := s.sessions.RevealPath(context.Background(), &qroutonv1.SessionServiceRevealPathRequest{Slug: slug, Path: path})
	return api.FromStatus(err)
}

func (s *Sessions) CopyAsset(slug, path string) error {
	_, err := s.sessions.CopyAsset(context.Background(), &qroutonv1.SessionServiceCopyAssetRequest{Slug: slug, Path: path})
	return api.FromStatus(err)
}

// Uncommitted answers an array even for a clean session, since the page reads its length.
func (s *Sessions) Uncommitted(slug string) ([]string, error) {
	resp, err := s.sessions.Uncommitted(context.Background(), &qroutonv1.SessionServiceUncommittedRequest{Slug: slug})
	if err != nil {
		return nil, api.FromStatus(err)
	}
	return append([]string{}, resp.GetRepositories()...), nil
}

func (s *Sessions) Cleanup(slug string) error {
	_, err := s.sessions.Cleanup(context.Background(), &qroutonv1.SessionServiceCleanupRequest{Slug: slug})
	return api.FromStatus(err)
}

type Term struct {
	terminals *terminals
}

func (t *Term) Ack(id, lifetime string, offset uint64) error {
	return t.terminals.ack(id, lifetime, offset)
}

func (t *Term) Start(id string, cols, rows int) error { return t.terminals.start(id, cols, rows) }

// Write is the user's input, which takes the terminal for this window.
func (t *Term) Write(id, encoded string) error { return t.terminals.write(id, encoded, false) }

// Reply is the terminal's own answer to a program, dropped unless this window holds it.
func (t *Term) Reply(id, encoded string) error { return t.terminals.write(id, encoded, true) }

func (t *Term) Take(id string) error { return t.terminals.take(id) }

func (t *Term) Resize(id string, cols, rows int) error { return t.terminals.resize(id, cols, rows) }

// A page mounts as an observer, then drives the terminal if nobody else does.
func (t *terminals) start(id string, cols, rows int) error {
	m := t.mount(id, terminalSize(cols, rows))
	err := api.FromStatus(t.observe(context.Background(), m, id, ""))
	if leftToReattach(err) {
		return nil
	}
	if errors.Is(err, core.ErrNotFound) {
		t.unmount(id)
	}
	return err
}

// leftToReattach is a call that found its stream gone, or replaced since the
// attach. The next stream's re-attach drives the terminal instead.
func leftToReattach(err error) bool {
	return errors.Is(err, api.ErrNoSubscriber) || errors.Is(err, api.ErrNoControl)
}

func (t *terminals) observe(ctx context.Context, m *mount, id, lifetime string) error {
	m.calls.Lock()
	defer m.calls.Unlock()
	a, err := t.Attach(ctx, &qroutonv1.AttachRequest{TerminalId: id, Lifetime: lifetime, Acks: true})
	if err != nil {
		return err
	}
	t.remember(id, a.GetLifetime(), a.GetGeneration(), a.GetRevision())
	return t.drive(ctx, m, id, a.GetLifetime())
}

// regain takes a terminal nobody drives, unless a call before this one has.
func (t *terminals) regain(ctx context.Context, id, lifetime string) error {
	m := t.mounting(id)
	if m == nil {
		return nil
	}
	m.calls.Lock()
	defer m.calls.Unlock()
	if held := t.current(id); held.generation != 0 || held.lifetime != lifetime {
		return nil
	}
	if err := t.drive(ctx, m, id, lifetime); !leftToReattach(api.FromStatus(err)) {
		return err
	}
	return nil
}

// drive never takes over, so a terminal another client drives stays theirs.
func (t *terminals) drive(ctx context.Context, m *mount, id, lifetime string) error {
	_, err := t.acquire(ctx, m, id, lifetime, false)
	if errors.Is(api.FromStatus(err), api.ErrTerminalBusy) {
		return nil
	}
	return err
}

func (t *terminals) acquire(ctx context.Context, m *mount, id, lifetime string, takeover bool) (grant, error) {
	size, _, _ := t.wanted(m)
	reply, err := t.AcquireControl(ctx, &qroutonv1.AcquireControlRequest{TerminalId: id, Lifetime: lifetime, Size: size, Takeover: takeover})
	if err != nil {
		return grant{}, err
	}
	t.remember(id, lifetime, reply.GetGeneration(), reply.GetRevision())
	t.applied(m, size)
	return grant{lifetime, reply.GetGeneration(), reply.GetRevision()}, nil
}

// ack is quiet about a daemon too old to pace, and about output nobody awaits
// an answer for any more.
func (t *terminals) ack(id, lifetime string, offset uint64) error {
	_, err := t.Ack(context.Background(), &qroutonv1.AckRequest{TerminalId: id, Lifetime: lifetime, Offset: offset})
	if status.Code(err) == codes.Unimplemented {
		return nil
	}
	err = api.FromStatus(err)
	if errors.Is(err, api.ErrNoSubscriber) || errors.Is(err, api.ErrLifetime) {
		return nil
	}
	return err
}

func (t *terminals) resize(id string, cols, rows int) error {
	m := t.resized(id, terminalSize(cols, rows))
	if m == nil {
		return nil
	}
	m.calls.Lock()
	defer m.calls.Unlock()
	size, held, settled := t.wanted(m)
	if held.generation == 0 || settled {
		return nil
	}
	_, err := t.Resize(context.Background(), &qroutonv1.ResizeRequest{TerminalId: id, Size: size, Lifetime: held.lifetime, Generation: held.generation})
	if err == nil {
		t.applied(m, size)
	}
	return api.FromStatus(err)
}

func terminalSize(cols, rows int) *qroutonv1.TerminalSize {
	return &qroutonv1.TerminalSize{Cols: int32(cols), Rows: int32(rows)}
}

// decodeInput is base64 because the page's keystrokes are bytes, and a
// bound string argument must be valid UTF-8.
func decodeInput(encoded string) ([]byte, error) {
	return base64.StdEncoding.DecodeString(encoded)
}

type Windows struct {
	chrome    *Chrome
	windows   qroutonv1.WindowServiceClient
	terminals *terminals
}

func (w *Windows) OpenShell() (string, error) {
	resp, err := w.windows.OpenShell(context.Background(), &qroutonv1.WindowServiceOpenShellRequest{Session: *w.chrome.target()})
	return resp.GetWindowId(), api.FromStatus(err)
}

func (w *Windows) OpenDocument(name string) (string, error) {
	resp, err := w.windows.OpenDocument(context.Background(), &qroutonv1.WindowServiceOpenDocumentRequest{Session: *w.chrome.target(), Name: name})
	return resp.GetWindowId(), api.FromStatus(err)
}

func (w *Windows) OpenDocumentAt(slug, name string, line int) (string, error) {
	resp, err := w.windows.OpenDocumentAt(context.Background(), &qroutonv1.WindowServiceOpenDocumentAtRequest{Session: slug, Name: name, Line: int32(line)})
	return resp.GetWindowId(), api.FromStatus(err)
}

func (w *Windows) Select(slug, id string) error {
	_, err := w.windows.Select(context.Background(), &qroutonv1.WindowServiceSelectRequest{Session: slug, WindowId: id})
	return api.FromStatus(err)
}

func (w *Windows) Reorder(slug, id string, to int) error {
	_, err := w.windows.Reorder(context.Background(), &qroutonv1.WindowServiceReorderRequest{Session: slug, WindowId: id, To: int32(to)})
	return api.FromStatus(err)
}

func (w *Windows) Ack(id, lifetime string, offset uint64) error {
	return w.terminals.ack(id, lifetime, offset)
}

func (w *Windows) Start(id string, cols, rows int) error { return w.terminals.start(id, cols, rows) }

func (w *Windows) Write(id, encoded string) error { return w.terminals.write(id, encoded, false) }

func (w *Windows) Reply(id, encoded string) error { return w.terminals.write(id, encoded, true) }

func (w *Windows) Take(id string) error { return w.terminals.take(id) }

func (w *Windows) Resize(id string, cols, rows int) error { return w.terminals.resize(id, cols, rows) }

func (w *Windows) Content(id string) (json.RawMessage, error) {
	resp, err := w.windows.Content(context.Background(), &qroutonv1.WindowServiceContentRequest{WindowId: id})
	return pageReply(resp.GetDocument(), err)
}

func (w *Windows) RenderDiagrams(id string, request uint64) (json.RawMessage, error) {
	resp, err := w.windows.RenderDiagrams(context.Background(), &qroutonv1.WindowServiceRenderDiagramsRequest{WindowId: id, Request: request})
	if err != nil {
		return nil, api.FromStatus(err)
	}
	return pagejson.List(resp.GetDiagrams()), nil
}

func (w *Windows) ReportViewport(id string, report json.RawMessage) error {
	var parsed qroutonv1.ViewportReport
	if err := pagejson.Unmarshal(report, &parsed); err != nil {
		return err
	}
	_, err := w.windows.ReportViewport(context.Background(), &qroutonv1.WindowServiceReportViewportRequest{WindowId: id, Report: &parsed})
	return api.FromStatus(err)
}

func (w *Windows) Close(id string) error {
	_, err := w.windows.Close(context.Background(), &qroutonv1.WindowServiceCloseRequest{WindowId: id})
	return api.FromStatus(err)
}

func (w *Windows) Surfaces(slug string) (json.RawMessage, error) {
	resp, err := w.windows.Surfaces(context.Background(), &qroutonv1.WindowServiceSurfacesRequest{Session: slug})
	return pageReply(resp.GetSurfaces(), err)
}

func (w *Windows) FocusAsset(slug, id string, index int) (json.RawMessage, error) {
	resp, err := w.windows.FocusAsset(context.Background(), &qroutonv1.WindowServiceFocusAssetRequest{Session: slug, WindowId: id, Index: int32(index)})
	return pageReply(resp.GetSelection(), err)
}

func (w *Windows) SaveAnswers(id, hash, text string) (string, error) {
	resp, err := w.windows.SaveAnswers(context.Background(), &qroutonv1.WindowServiceSaveAnswersRequest{WindowId: id, Hash: hash, Text: text})
	return resp.GetHash(), api.FromStatus(err)
}

// conversation runs send as input to the conversation of the document in window id.
func (w *Windows) conversation(id string, send func(ctx context.Context, terminal string, held grant) error) error {
	session, err := w.terminals.Session(context.Background(), &qroutonv1.SessionRequest{TerminalId: id})
	if err != nil {
		return api.FromStatus(err)
	}
	terminal := session.GetConversationId()
	if w.terminals.mounting(terminal) == nil {
		return api.FromStatus(send(context.Background(), terminal, grant{}))
	}
	return w.terminals.await(terminal, func(ctx context.Context, held grant) error {
		return api.FromStatus(send(ctx, terminal, held))
	})
}

func (w *Windows) SendSpecAnswers(id string) error {
	return w.conversation(id, func(ctx context.Context, terminal string, held grant) error {
		_, err := w.windows.SendSpecAnswers(ctx, &qroutonv1.WindowServiceSendSpecAnswersRequest{WindowId: id, TerminalId: terminal, Lifetime: held.lifetime, Generation: held.generation})
		return err
	})
}

func (w *Windows) SendAuditTriage(id string) error {
	return w.conversation(id, func(ctx context.Context, terminal string, held grant) error {
		_, err := w.windows.SendAuditTriage(ctx, &qroutonv1.WindowServiceSendAuditTriageRequest{WindowId: id, TerminalId: terminal, Lifetime: held.lifetime, Generation: held.generation})
		return err
	})
}

func (w *Windows) SendTodoUpdate(id string) error {
	return w.conversation(id, func(ctx context.Context, terminal string, held grant) error {
		_, err := w.windows.SendTodoUpdate(ctx, &qroutonv1.WindowServiceSendTodoUpdateRequest{WindowId: id, TerminalId: terminal, Lifetime: held.lifetime, Generation: held.generation})
		return err
	})
}

type BugReports struct {
	reports qroutonv1.BugReportServiceClient
}

func (b *BugReports) Load(slug, requestID string) (json.RawMessage, error) {
	resp, err := b.reports.Load(context.Background(), &qroutonv1.BugReportServiceLoadRequest{Slug: slug, RequestId: requestID})
	return pageReply(resp.GetPreview(), err)
}

func (b *BugReports) Cancel(slug, requestID string) (json.RawMessage, error) {
	resp, err := b.reports.Cancel(context.Background(), &qroutonv1.BugReportServiceCancelRequest{Slug: slug, RequestId: requestID})
	return pageReply(resp.GetReport(), err)
}

func (b *BugReports) Confirm(slug, requestID string) (json.RawMessage, error) {
	resp, err := b.reports.Confirm(context.Background(), &qroutonv1.BugReportServiceConfirmRequest{Slug: slug, RequestId: requestID})
	return pageReply(resp.GetReport(), err)
}

type Chrome struct {
	chrome qroutonv1.ChromeServiceClient
	shown  atomic.Pointer[string]
}

// A click belongs to the chrome delivered to this page, including the dashboard.
func (c *Chrome) target() *string {
	if slug := c.shown.Load(); slug != nil {
		return slug
	}
	return new(string)
}

func (c *Chrome) AgentTree(slug string) (json.RawMessage, error) {
	resp, err := c.chrome.AgentTree(context.Background(), &qroutonv1.ChromeServiceAgentTreeRequest{Slug: slug})
	return pageReply(resp.GetTree(), err)
}

func (c *Chrome) Snapshot() (json.RawMessage, error) {
	before := c.shown.Load()
	resp, err := c.chrome.Snapshot(context.Background(), &qroutonv1.ChromeServiceSnapshotRequest{})
	if err == nil {
		slug := resp.GetFields().GetSlug()
		c.shown.CompareAndSwap(before, &slug)
	}
	return pageReply(resp.GetFields(), err)
}

type Assembly struct {
	assembly qroutonv1.AssemblyServiceClient
}

func (a *Assembly) Prefixes() ([]string, error) {
	resp, err := a.assembly.Prefixes(context.Background(), &qroutonv1.AssemblyServicePrefixesRequest{})
	return resp.GetPrefixes(), api.FromStatus(err)
}

func (a *Assembly) Runners() (json.RawMessage, error) {
	resp, err := a.assembly.Runners(context.Background(), &qroutonv1.AssemblyServiceRunnersRequest{})
	return pageList(resp.GetRunners(), err)
}

func (a *Assembly) Check(in json.RawMessage) (json.RawMessage, error) {
	draft, err := pageInput(in, &qroutonv1.DraftInput{})
	if err != nil {
		return nil, err
	}
	resp, err := a.assembly.Check(context.Background(), &qroutonv1.AssemblyServiceCheckRequest{Draft: draft})
	return pageList(resp.GetProblems(), err)
}

func (a *Assembly) CheckSlug(in json.RawMessage) (json.RawMessage, error) {
	draft, err := pageInput(in, &qroutonv1.DraftInput{})
	if err != nil {
		return nil, err
	}
	resp, err := a.assembly.CheckSlug(context.Background(), &qroutonv1.AssemblyServiceCheckSlugRequest{Draft: draft})
	return pageList(resp.GetProblems(), err)
}

func (a *Assembly) Preview(in json.RawMessage) (string, error) {
	draft, err := pageInput(in, &qroutonv1.DraftInput{})
	if err != nil {
		return "", err
	}
	resp, err := a.assembly.Preview(context.Background(), &qroutonv1.AssemblyServicePreviewRequest{Draft: draft})
	return resp.GetBranch(), api.FromStatus(err)
}

func (a *Assembly) Fetch(url string) (json.RawMessage, error) {
	resp, err := a.assembly.Fetch(context.Background(), &qroutonv1.AssemblyServiceFetchRequest{Url: url})
	return pageReply(resp.GetTicket(), err)
}

func (a *Assembly) Pending() (string, error) {
	resp, err := a.assembly.Pending(context.Background(), &qroutonv1.AssemblyServicePendingRequest{})
	return resp.GetTicket(), api.FromStatus(err)
}

func (a *Assembly) Begin() (json.RawMessage, error) {
	resp, err := a.assembly.Begin(context.Background(), &qroutonv1.AssemblyServiceBeginRequest{})
	return pageReply(resp.GetSeed(), err)
}

func (a *Assembly) End(generation uint64) error {
	_, err := a.assembly.End(context.Background(), &qroutonv1.AssemblyServiceEndRequest{Generation: generation})
	return api.FromStatus(err)
}

func (a *Assembly) Create(in json.RawMessage) error {
	draft, err := pageInput(in, &qroutonv1.DraftInput{})
	if err != nil {
		return err
	}
	_, err = a.assembly.Create(context.Background(), &qroutonv1.AssemblyServiceCreateRequest{Draft: draft})
	return api.FromStatus(err)
}

type Repositories struct {
	repos qroutonv1.RepositoryServiceClient
}

func (r *Repositories) Cached() (json.RawMessage, error) {
	resp, err := r.repos.Cached(context.Background(), &qroutonv1.RepositoryServiceCachedRequest{})
	return pageList(resp.GetRepos(), err)
}

func (r *Repositories) Select(picks json.RawMessage) (json.RawMessage, error) {
	parsed, err := pagejson.UnmarshalList(picks, func() *qroutonv1.RepoPick { return &qroutonv1.RepoPick{} })
	if err != nil {
		return nil, err
	}
	resp, err := r.repos.Select(context.Background(), &qroutonv1.RepositoryServiceSelectRequest{Picks: parsed})
	return pageList(resp.GetSelections(), err)
}

func (r *Repositories) Branches(id string) (json.RawMessage, error) {
	resp, err := r.repos.Branches(context.Background(), &qroutonv1.RepositoryServiceBranchesRequest{Id: id})
	return pageReply(resp.GetBranches(), err)
}

func (r *Repositories) Refresh() (int, error) {
	resp, err := r.repos.Refresh(context.Background(), &qroutonv1.RepositoryServiceRefreshRequest{})
	return int(resp.GetGeneration()), api.FromStatus(err)
}

type Orgs struct {
	repos qroutonv1.RepositoryServiceClient
}

func (o *Orgs) List() ([]string, error) {
	resp, err := o.repos.ListOrgs(context.Background(), &qroutonv1.RepositoryServiceListOrgsRequest{})
	return resp.GetOrgs(), api.FromStatus(err)
}

type Picker struct {
	picker qroutonv1.PickerServiceClient
}

func (p *Picker) Escalate(slug string) error {
	_, err := p.picker.Escalate(context.Background(), &qroutonv1.PickerServiceEscalateRequest{Slug: slug})
	return api.FromStatus(err)
}

func (p *Picker) Load(slug string) (json.RawMessage, error) {
	resp, err := p.picker.Load(context.Background(), &qroutonv1.PickerServiceLoadRequest{Slug: slug})
	return pageReply(resp.GetFields(), err)
}

// Confirm passes the page's call context on, so an add ends with the call.
func (p *Picker) Confirm(ctx context.Context, slug, requestID string, in json.RawMessage) error {
	input, err := pageInput(in, &qroutonv1.PickerInput{})
	if err != nil {
		return err
	}
	_, err = p.picker.Confirm(ctx, &qroutonv1.PickerServiceConfirmRequest{Slug: slug, RequestId: requestID, Input: input})
	return api.FromStatus(err)
}

func (p *Picker) Cancel(slug, requestID string) error {
	_, err := p.picker.Cancel(context.Background(), &qroutonv1.PickerServiceCancelRequest{Slug: slug, RequestId: requestID})
	return api.FromStatus(err)
}

func (p *Picker) Abort(slug string) (bool, error) {
	resp, err := p.picker.Abort(context.Background(), &qroutonv1.PickerServiceAbortRequest{Slug: slug})
	return resp.GetRunning(), api.FromStatus(err)
}

type Settings struct {
	settings qroutonv1.SettingsServiceClient
	quit     *askedQuit
}

func (s *Settings) Load() (json.RawMessage, error) {
	resp, err := s.settings.Load(context.Background(), &qroutonv1.SettingsServiceLoadRequest{})
	return pageReply(resp.GetView(), err)
}

func (s *Settings) Save(in json.RawMessage) (json.RawMessage, error) {
	req, err := pageInput(in, &qroutonv1.SettingsServiceSaveRequest{})
	if err != nil || req.Input == nil {
		input, err := pageInput(in, &qroutonv1.SettingsInput{})
		if err != nil {
			return nil, err
		}
		req = &qroutonv1.SettingsServiceSaveRequest{Input: input}
	}
	resp, err := s.settings.Save(context.Background(), req)
	return pageReply(resp.GetResult(), err)
}

func (s *Settings) AdjustUIScale(action string) (int, error) {
	resp, err := s.settings.AdjustUIScale(context.Background(), &qroutonv1.SettingsServiceAdjustUIScaleRequest{Action: action})
	return int(resp.GetScale()), api.FromStatus(err)
}

func (s *Settings) GitHubStatus() (json.RawMessage, error) {
	resp, err := s.settings.GitHubStatus(context.Background(), &qroutonv1.SettingsServiceGitHubStatusRequest{})
	return pageReply(resp.GetStatus(), err)
}

func (s *Settings) Relaunch() error {
	_, err := s.settings.Relaunch(context.Background(), &qroutonv1.SettingsServiceRelaunchRequest{})
	if err != nil {
		return api.FromStatus(err)
	}
	return s.quit.honour()
}

func (s *Settings) OpenConfig() error {
	_, err := s.settings.OpenConfig(context.Background(), &qroutonv1.SettingsServiceOpenConfigRequest{})
	return api.FromStatus(err)
}

func (s *Settings) InstallLinear() (json.RawMessage, error) {
	resp, err := s.settings.InstallLinear(context.Background(), &qroutonv1.SettingsServiceInstallLinearRequest{})
	return pageReply(resp.GetLinear(), err)
}

// chooser asks this machine for a directory, hidden ones shown or not.
// Cancelling answers the empty string, so the field keeps what it had.
type chooser func(showHidden bool) (string, error)

type Profiles struct {
	chrome   *Chrome
	profiles qroutonv1.ProfileServiceClient
	choose   chooser
}

func (p *Profiles) View() (json.RawMessage, error) {
	resp, err := p.profiles.View(context.Background(), &qroutonv1.ProfileServiceViewRequest{})
	return pageReply(resp.GetView(), err)
}

func (p *Profiles) Suggest(runner, label string) (json.RawMessage, error) {
	resp, err := p.profiles.Suggest(context.Background(), &qroutonv1.ProfileServiceSuggestRequest{Runner: runner, Label: label})
	return pageReply(resp.GetSuggestion(), err)
}

func (p *Profiles) Add(in json.RawMessage) (json.RawMessage, error) {
	input, err := pageInput(in, &qroutonv1.ProfileInput{})
	if err != nil {
		return nil, err
	}
	resp, err := p.profiles.Add(context.Background(), &qroutonv1.ProfileServiceAddRequest{Input: input})
	return pageReply(resp.GetView(), err)
}

func (p *Profiles) Rename(runner, id, label string) (json.RawMessage, error) {
	resp, err := p.profiles.Rename(context.Background(), &qroutonv1.ProfileServiceRenameRequest{Runner: runner, Id: id, Label: label})
	return pageReply(resp.GetView(), err)
}

func (p *Profiles) Delete(runner, id string) (json.RawMessage, error) {
	resp, err := p.profiles.Delete(context.Background(), &qroutonv1.ProfileServiceDeleteRequest{Runner: runner, Id: id})
	return pageReply(resp.GetView(), err)
}

func (p *Profiles) Status() (json.RawMessage, error) {
	resp, err := p.profiles.Status(context.Background(), &qroutonv1.ProfileServiceStatusRequest{})
	return pageList(resp.GetStatuses(), err)
}

func (p *Profiles) SignIn(runner, id string) (string, error) {
	resp, err := p.profiles.SignIn(context.Background(), &qroutonv1.ProfileServiceSignInRequest{Runner: runner, Id: id, Session: p.chrome.target()})
	return resp.GetWindowId(), api.FromStatus(err)
}

// ChooseFolder opens this machine's picker, hidden folders shown, since a
// runner's own folder is a dot-folder.
func (p *Profiles) ChooseFolder() (string, error) { return p.choose(true) }

type FirstRun struct {
	firstRun qroutonv1.FirstRunServiceClient
	choose   chooser
	quit     *askedQuit
}

func (f *FirstRun) Login() (string, error) {
	resp, err := f.firstRun.Login(context.Background(), &qroutonv1.FirstRunServiceLoginRequest{})
	return resp.GetLogin(), api.FromStatus(err)
}

func (f *FirstRun) ChooseRoot() (string, error) { return f.choose(false) }

func (f *FirstRun) ThoughtsDefault(root string) (string, error) {
	resp, err := f.firstRun.ThoughtsDefault(context.Background(), &qroutonv1.FirstRunServiceThoughtsDefaultRequest{Root: root})
	return resp.GetThoughts(), api.FromStatus(err)
}

func (f *FirstRun) Save(in json.RawMessage) (json.RawMessage, error) {
	input, err := pageInput(in, &qroutonv1.FirstRunInput{})
	if err != nil {
		return nil, err
	}
	resp, err := f.firstRun.Save(context.Background(), &qroutonv1.FirstRunServiceSaveRequest{Input: input})
	if err == nil && resp.GetResult().GetRelaunching() {
		err = f.quit.honour()
	}
	return pageReply(resp.GetResult(), err)
}

type Placement struct {
	placement qroutonv1.PlacementServiceClient
}

func (p *Placement) Check() error {
	_, err := p.placement.Check(context.Background(), &qroutonv1.PlacementServiceCheckRequest{})
	return api.FromStatus(err)
}

func (p *Placement) Report() (json.RawMessage, error) {
	resp, err := p.placement.Report(context.Background(), &qroutonv1.PlacementServiceReportRequest{})
	return pageReply(resp.GetView(), err)
}

func (p *Placement) Move(slugs []string) (json.RawMessage, error) {
	resp, err := p.placement.Move(context.Background(), &qroutonv1.PlacementServiceMoveRequest{Slugs: slugs})
	return pageList(resp.GetOutcomes(), err)
}

func (p *Placement) Close() error {
	_, err := p.placement.Close(context.Background(), &qroutonv1.PlacementServiceCloseRequest{})
	return api.FromStatus(err)
}
