package desktop

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/api/pagejson"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/placement"
	"github.com/kieranajp/qrouton/internal/session"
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

func (t *Term) Start(id string, cols, rows int) error { return t.terminals.start(id, cols, rows) }

func (t *Term) Write(id, encoded string) error { return write(t.terminals, id, encoded) }

func (t *Term) Resize(id string, cols, rows int) error { return t.terminals.resize(id, cols, rows) }

// start is the page mounting a terminal. It starts one nothing has, and
// otherwise replays the whole ring, since the page keeps no offset. The mount
// is recorded before the attach so a re-attach running meanwhile cannot skip it.
func (t *terminals) start(id string, cols, rows int) error {
	size := terminalSize(cols, rows)
	t.mount(id)
	_, err := t.Attach(context.Background(), &qroutonv1.AttachRequest{TerminalId: id, Size: size})
	if api.NoSubscriber(err) {
		return nil
	}
	err = api.FromStatus(err)
	if errors.Is(err, core.ErrNotFound) {
		t.unmount(id)
	}
	return err
}

func write(terminals qroutonv1.TerminalServiceClient, id, encoded string) error {
	data, err := decodeInput(encoded)
	if err != nil {
		return err
	}
	_, err = terminals.Write(context.Background(), &qroutonv1.WriteRequest{TerminalId: id, Data: data})
	return api.FromStatus(err)
}

func (t *terminals) resize(id string, cols, rows int) error {
	size := terminalSize(cols, rows)
	if _, err := t.Resize(context.Background(), &qroutonv1.ResizeRequest{TerminalId: id, Size: size}); err != nil {
		return api.FromStatus(err)
	}
	return nil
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
	windows   qroutonv1.WindowServiceClient
	terminals *terminals
}

func (w *Windows) OpenShell() (string, error) {
	resp, err := w.windows.OpenShell(context.Background(), &qroutonv1.WindowServiceOpenShellRequest{})
	return resp.GetWindowId(), api.FromStatus(err)
}

func (w *Windows) OpenDocument(name string) (string, error) {
	resp, err := w.windows.OpenDocument(context.Background(), &qroutonv1.WindowServiceOpenDocumentRequest{Name: name})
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

func (w *Windows) Start(id string, cols, rows int) error { return w.terminals.start(id, cols, rows) }

func (w *Windows) Write(id, encoded string) error { return write(w.terminals, id, encoded) }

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

func (w *Windows) SendSpecAnswers(id string) error {
	_, err := w.windows.SendSpecAnswers(context.Background(), &qroutonv1.WindowServiceSendSpecAnswersRequest{WindowId: id})
	return api.FromStatus(err)
}

func (w *Windows) SendAuditTriage(id string) error {
	_, err := w.windows.SendAuditTriage(context.Background(), &qroutonv1.WindowServiceSendAuditTriageRequest{WindowId: id})
	return api.FromStatus(err)
}

func (w *Windows) SendTodoUpdate(id string) error {
	_, err := w.windows.SendTodoUpdate(context.Background(), &qroutonv1.WindowServiceSendTodoUpdateRequest{WindowId: id})
	return api.FromStatus(err)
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

type Chrome struct{ chrome qroutonv1.ChromeServiceClient }

func (c *Chrome) AgentTree(slug string) (json.RawMessage, error) {
	resp, err := c.chrome.AgentTree(context.Background(), &qroutonv1.ChromeServiceAgentTreeRequest{Slug: slug})
	return pageReply(resp.GetTree(), err)
}

func (c *Chrome) Snapshot() (json.RawMessage, error) {
	resp, err := c.chrome.Snapshot(context.Background(), &qroutonv1.ChromeServiceSnapshotRequest{})
	return pageReply(resp.GetFields(), err)
}

type Assembly struct{ assembly *core.Assembly }

func (a *Assembly) Prefixes() []string { return a.assembly.Prefixes() }

func (a *Assembly) Runners() ([]assembly.Runner, error) { return a.assembly.Runners() }

func (a *Assembly) Check(in core.DraftInput) []assembly.Problem { return a.assembly.Check(in) }

func (a *Assembly) CheckSlug(in core.DraftInput) []assembly.Problem { return a.assembly.CheckSlug(in) }

func (a *Assembly) Preview(in core.DraftInput) string { return a.assembly.Preview(in) }

func (a *Assembly) Fetch(url string) (core.TicketFields, error) { return a.assembly.Fetch(url) }

func (a *Assembly) Pending() string { return a.assembly.Pending() }

func (a *Assembly) Begin() core.AssemblySeed { return a.assembly.Begin() }

func (a *Assembly) End(generation uint64) { a.assembly.End(generation) }

func (a *Assembly) Create(in core.DraftInput) error { return a.assembly.Create(in) }

type Repositories struct{ repos *core.Repositories }

func (r *Repositories) Cached() []github.Repo { return r.repos.Cached() }

func (r *Repositories) Select(picks []core.RepoPick) []session.RepoSelection {
	return r.repos.Select(picks)
}

func (r *Repositories) Branches(id string) core.BranchList { return r.repos.Branches(id) }

func (r *Repositories) Refresh() int { return r.repos.Refresh() }

type Orgs struct{ orgs *core.Orgs }

func (o *Orgs) List() []string { return o.orgs.List() }

type Picker struct{ picker *core.Picker }

func (p *Picker) Escalate(slug string) error { return p.picker.Escalate(slug) }

func (p *Picker) Load(slug string) (core.PickerFields, error) { return p.picker.Load(slug) }

func (p *Picker) Confirm(ctx context.Context, slug, requestID string, in core.PickerInput) error {
	return p.picker.Confirm(ctx, slug, requestID, in)
}

func (p *Picker) Cancel(slug, requestID string) error { return p.picker.Cancel(slug, requestID) }

func (p *Picker) Abort(slug string) (bool, error) { return p.picker.Abort(slug) }

type Settings struct{ settings *core.Settings }

func (s *Settings) Load() core.SettingsView { return s.settings.Load() }

func (s *Settings) Save(in core.SettingsInput) (core.SaveResult, error) { return s.settings.Save(in) }

func (s *Settings) AdjustUIScale(action string) (int, error) { return s.settings.AdjustUIScale(action) }

func (s *Settings) GitHubStatus() core.GitHubStatus { return s.settings.GitHubStatus() }

func (s *Settings) Relaunch() error { return s.settings.Relaunch() }

func (s *Settings) OpenConfig() error { return s.settings.OpenConfig() }

func (s *Settings) InstallLinear() (core.LinearView, error) { return s.settings.InstallLinear() }

type Profiles struct{ profiles *core.Profiles }

func (p *Profiles) View() (core.ProfilesView, error) { return p.profiles.View() }

func (p *Profiles) Suggest(runner, label string) core.ProfileSuggestion {
	return p.profiles.Suggest(runner, label)
}

func (p *Profiles) Add(in core.ProfileInput) (core.ProfilesView, error) { return p.profiles.Add(in) }

func (p *Profiles) Rename(runner, id, label string) (core.ProfilesView, error) {
	return p.profiles.Rename(runner, id, label)
}

func (p *Profiles) Delete(runner, id string) (core.ProfilesView, error) {
	return p.profiles.Delete(runner, id)
}

func (p *Profiles) Status() ([]core.ProfileStatus, error) { return p.profiles.Status() }

func (p *Profiles) SignIn(runner, id string) (string, error) { return p.profiles.SignIn(runner, id) }

func (p *Profiles) ChooseFolder() (string, error) { return p.profiles.ChooseFolder() }

type FirstRun struct{ firstRun *core.FirstRun }

func (f *FirstRun) Login() string { return f.firstRun.Login() }

func (f *FirstRun) ChooseRoot() (string, error) { return f.firstRun.ChooseRoot() }

func (f *FirstRun) ThoughtsDefault(root string) string { return f.firstRun.ThoughtsDefault(root) }

func (f *FirstRun) Save(in core.FirstRunInput) (core.FirstRunResult, error) {
	return f.firstRun.Save(in)
}

type Placement struct{ placement *core.Placement }

func (p *Placement) Check() error { return p.placement.Check() }

func (p *Placement) Report() core.PlacementView { return p.placement.Report() }

func (p *Placement) Move(slugs []string) []placement.Outcome { return p.placement.Move(slugs) }

func (p *Placement) Close() error { return p.placement.Close() }
