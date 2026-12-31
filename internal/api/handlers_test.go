package api

import (
	"context"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/lineartools"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/ticket"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc/codes"
)

// Catches a handler that calls the wrong core method, or none, or loses what it
// was given or answered. Each row looks for an effect only its own method has.
func TestEachHandlerReachesItsOwnCoreMethod(t *testing.T) {
	for _, rows := range [][]handlerRow{sessionRows(), repositoryRows(), pickerRows(), settingsRows()} {
		for _, row := range rows {
			t.Run(row.method, row.run)
		}
	}
}

// Catches an expected refusal of a setup endpoint that reaches the client as an
// unclassified Unknown, so a caller could tell it apart only by its text.
func TestEveryExpectedSetupRefusalArrivesWithItsReason(t *testing.T) {
	conn := hello(t, serve(t, newFakeOllama()))
	ctx := context.Background()
	assembler, settings := qroutonv1.NewAssemblyServiceClient(conn), qroutonv1.NewSettingsServiceClient(conn)
	firstRun, profiles := qroutonv1.NewFirstRunServiceClient(conn), qroutonv1.NewProfileServiceClient(conn)
	picker := qroutonv1.NewPickerServiceClient(conn)
	refusal := func(_ any, err error) error { return err }
	// A signed-out gh and no environment token; PATH goes back before the
	// other cases, which may run git.
	path := os.Getenv("PATH")
	t.Setenv("PATH", t.TempDir())
	t.Setenv("GITHUB_TOKEN", "")
	seed, err := assembler.Begin(ctx, &qroutonv1.AssemblyServiceBeginRequest{})
	if err != nil {
		t.Fatal(err)
	}
	signedOut := refusal(assembler.Fetch(ctx, &qroutonv1.AssemblyServiceFetchRequest{Url: "https://github.com/acme/api/issues/42"}))
	t.Setenv("PATH", path)
	for _, tc := range []struct {
		name     string
		err      error
		code     codes.Code
		reason   string
		sentinel error
	}{
		{"Assembly.Runners with no launcher", refusal(assembler.Runners(ctx, &qroutonv1.AssemblyServiceRunnersRequest{})),
			codes.Internal, "NO_AGENT_COMMAND", core.ErrNoAgentCommand},
		{"Assembly.Create with no editing repository", refusal(assembler.Create(ctx, &qroutonv1.AssemblyServiceCreateRequest{Draft: &qroutonv1.DraftInput{Name: "Tidy", Entropy: seed.GetSeed().GetEntropy()}})),
			codes.InvalidArgument, "DRAFT_REFUSED", core.ErrDraftRefused},
		{"Assembly.Fetch of no ticket", refusal(assembler.Fetch(ctx, &qroutonv1.AssemblyServiceFetchRequest{Url: "not a ticket"})),
			codes.InvalidArgument, "TICKET_UNSUPPORTED", ticket.ErrUnsupportedProvider},
		{"Assembly.Fetch of a GitHub issue signed out", signedOut,
			codes.FailedPrecondition, "GITHUB_NO_TOKEN", github.ErrNoToken},
		{"Settings.AdjustUIScale sideways", refusal(settings.AdjustUIScale(ctx, &qroutonv1.SettingsServiceAdjustUIScaleRequest{Action: "sideways"})),
			codes.InvalidArgument, "UI_SCALE_ACTION", core.ErrUIScaleAction},
		{"Settings.Save with blank owners", refusal(settings.Save(ctx, &qroutonv1.SettingsServiceSaveRequest{Input: &qroutonv1.SettingsInput{Orgs: []string{" "}, Root: t.TempDir()}})),
			codes.InvalidArgument, "SETTINGS_REFUSED", core.ErrSettingsRefused},
		{"Settings.Relaunch with no relauncher", refusal(settings.Relaunch(ctx, &qroutonv1.SettingsServiceRelaunchRequest{})),
			codes.Internal, "NO_RELAUNCH", core.ErrNoRelaunch},
		{"FirstRun.Save with blank owners", refusal(firstRun.Save(ctx, &qroutonv1.FirstRunServiceSaveRequest{Input: &qroutonv1.FirstRunInput{Orgs: []string{" "}, Root: t.TempDir()}})),
			codes.InvalidArgument, "SETTINGS_REFUSED", core.ErrSettingsRefused},
		{"Profiles.Rename of a gone profile", refusal(profiles.Rename(ctx, &qroutonv1.ProfileServiceRenameRequest{Runner: "claude", Id: "ghost", Label: "Ghost"})),
			codes.FailedPrecondition, "PROFILE_MISSING", core.ErrProfileMissing},
		{"Profiles.Add with no name", refusal(profiles.Add(ctx, &qroutonv1.ProfileServiceAddRequest{Input: &qroutonv1.ProfileInput{Runner: "claude", Label: " "}})),
			codes.InvalidArgument, "PROFILE_LABEL", core.ErrProfileLabel},
		{"Profiles.SignIn with no session shown", refusal(profiles.SignIn(ctx, &qroutonv1.ProfileServiceSignInRequest{Runner: "claude"})),
			codes.FailedPrecondition, "NO_SESSION_SHOWN", core.ErrNoSessionShown},
		{"Picker.Load of no session", refusal(picker.Load(ctx, &qroutonv1.PickerServiceLoadRequest{Slug: "kraken"})),
			codes.NotFound, "NOT_FOUND", core.ErrNotFound},
	} {
		t.Run(tc.name, func(t *testing.T) { refusedWith(t, tc.err, tc.code, tc.reason, tc.sentinel) })
	}
}

type handlerRow struct {
	method string
	run    func(*testing.T)
}

// must is a reply whose call has to succeed.
func must[T any](t *testing.T) func(T, error) T {
	return func(resp T, err error) T {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
		return resp
	}
}

func sessionRows() []handlerRow {
	sessions := func(t *testing.T, b *bench) qroutonv1.SessionServiceClient {
		return qroutonv1.NewSessionServiceClient(hello(t, b.p))
	}
	return []handlerRow{
		{"Session.SwitchProfile", func(t *testing.T) {
			b := serveBench(t, func(b *bench, _ *core.Options, m *session.Manifest) {
				b.cfg.Profiles = map[string][]config.RunnerProfile{"claude": {{ID: "work", Label: "Work", Dir: t.TempDir()}}}
				m.Runner = "claude"
			})
			before, _ := b.launcher.booted()
			_, err := sessions(t, b).SwitchProfile(t.Context(), &qroutonv1.SessionServiceSwitchProfileRequest{Slug: benchSlug, Profile: "work"})
			refusedWith(t, err, codes.FailedPrecondition, "NO_CONVERSATION", core.ErrNoConversation)
			// Windows match this text to tell the user to say something first.
			if !strings.Contains(err.Error(), core.ErrNoConversation.Error()) {
				t.Fatalf("the refusal lost its text: %v", err)
			}
			if after, _ := b.launcher.booted(); after != before {
				t.Fatalf("a refused switch started %d agents", after-before)
			}
		}},
		{"Session.CycleSticker", func(t *testing.T) {
			b := serveBench(t, func(b *bench, _ *core.Options, _ *session.Manifest) {
				b.cfg.Stickers = &[]config.Sticker{{ID: "mine", Colour: "red", Symbol: "star", Label: "Mine"}}
			})
			resp := must[*qroutonv1.SessionServiceCycleStickerResponse](t)(sessions(t, b).CycleSticker(t.Context(), &qroutonv1.SessionServiceCycleStickerRequest{Slug: benchSlug}))
			if m, err := session.Load(b.dir); err != nil || m.Sticker != "mine" || resp.GetSticker() != "mine" {
				t.Fatalf("answered %q and saved %q, %v, want the configured sticker", resp.GetSticker(), m.Sticker, err)
			}
		}},
		{"Session.RevealPath", func(t *testing.T) {
			b := serveBench(t, nil)
			inside := filepath.Dir(b.write(t, "thoughts/notes.md", "# notes"))
			window := attach(t, b.p, core.CapabilityReveal)
			revealed := make(chan error, 1)
			go func() {
				_, err := qroutonv1.NewSessionServiceClient(window.conn).RevealPath(t.Context(), &qroutonv1.SessionServiceRevealPathRequest{Slug: benchSlug, Path: inside})
				revealed <- err
			}()
			call := window.next(t)
			if got := string(call.GetReveal().GetPath()); got != inside {
				t.Fatalf("the window was asked to reveal %q, want %q", got, inside)
			}
			if err := window.answer(t, &qroutonv1.CapabilityServiceAnswerRequest{Id: call.GetId()}); err != nil {
				t.Fatal(err)
			}
			if err := <-revealed; err != nil {
				t.Fatal(err)
			}
		}},
	}
}

func repositoryRows() []handlerRow {
	// known serves a core whose cached list holds acme/api. Nothing reaches the
	// network, because the machine has no GitHub token.
	known := func(t *testing.T) (*bench, window, qroutonv1.RepositoryServiceClient) {
		b := serveBench(t, func(b *bench, _ *core.Options, _ *session.Manifest) {
			if err := github.WriteRepoCache(b.cfg.Orgs, []github.Repo{{Org: "acme", Name: "api", DefaultBranch: "trunk"}}); err != nil {
				t.Fatal(err)
			}
		})
		w := watch(t, b.p, nil)
		return b, w, qroutonv1.NewRepositoryServiceClient(w)
	}
	return []handlerRow{
		{"Repository.Cached", func(t *testing.T) {
			_, _, repos := known(t)
			got := must[*qroutonv1.RepositoryServiceCachedResponse](t)(repos.Cached(t.Context(), &qroutonv1.RepositoryServiceCachedRequest{})).GetRepos()
			if len(got) != 1 || got[0].GetOrg() != "acme" || got[0].GetName() != "api" || got[0].GetDefaultBranch() != "trunk" {
				t.Fatalf("Cached = %v", got)
			}
		}},
		{"Repository.Select", func(t *testing.T) {
			_, _, repos := known(t)
			got := must[*qroutonv1.RepositoryServiceSelectResponse](t)(repos.Select(t.Context(), &qroutonv1.RepositoryServiceSelectRequest{Picks: []*qroutonv1.RepoPick{
				{Id: "acme/api", Role: "editing", Base: "release"}, {Id: "acme/gone", Role: "editing"}}})).GetSelections()
			if len(got) != 1 || got[0].GetRepo().GetName() != "api" || got[0].GetRole() != "editing" || got[0].GetBase() != "release" {
				t.Fatalf("Select = %v, want acme/api alone", got)
			}
		}},
		{"Repository.Branches", func(t *testing.T) {
			_, _, repos := known(t)
			got := must[*qroutonv1.RepositoryServiceBranchesResponse](t)(repos.Branches(t.Context(), &qroutonv1.RepositoryServiceBranchesRequest{Id: "acme/api"})).GetBranches()
			if got.GetDefaultBranch() != "trunk" || !slices.Equal(got.GetBranches(), []string{"trunk"}) || got.GetError() == "" {
				t.Fatalf("Branches with no token = %v, want the known default and an error", got)
			}
		}},
	}
}

func pickerRows() []handlerRow {
	return []handlerRow{
		{"Picker.Cancel", func(t *testing.T) {
			b := serveBench(t, nil)
			if err := b.agent(t).Picker(t.Context(), workbench.PickerRequest{SessionRoot: b.dir, Deadline: time.Now().Add(time.Hour)}); err != nil {
				t.Fatal(err)
			}
			pending := b.p.core.Sessions.Current().PendingPicker
			if pending() == nil {
				t.Fatal("the agent's request opened no picker")
			}
			client := qroutonv1.NewPickerServiceClient(hello(t, b.p))
			must[*qroutonv1.PickerServiceCancelResponse](t)(client.Cancel(t.Context(), &qroutonv1.PickerServiceCancelRequest{Slug: benchSlug, RequestId: "another"}))
			if pending() == nil {
				t.Fatal("cancelling another request closed this picker")
			}
			must[*qroutonv1.PickerServiceCancelResponse](t)(client.Cancel(t.Context(), &qroutonv1.PickerServiceCancelRequest{Slug: benchSlug, RequestId: pending().ID}))
			if pending() != nil {
				t.Fatal("Cancel left the picker open")
			}
		}},
	}
}

func settingsRows() []handlerRow {
	return []handlerRow{
		{"Settings.GitHubStatus", func(t *testing.T) {
			b := serveBench(t, nil)
			got := must[*qroutonv1.SettingsServiceGitHubStatusResponse](t)(qroutonv1.NewSettingsServiceClient(hello(t, b.p)).GitHubStatus(t.Context(), &qroutonv1.SettingsServiceGitHubStatusRequest{})).GetStatus()
			if got.GetState() != string(github.CredentialSignedOut) || got.GetVariable() != github.TokenEnvVar() {
				t.Fatalf("GitHubStatus with gh signed out = %v", got)
			}
			holds(t, b.asked, "gh")
		}},
		{"Settings.InstallLinear", func(t *testing.T) {
			b := serveBench(t, func(_ *bench, opts *core.Options, _ *session.Manifest) {
				opts.LinearCommand = []string{"/bin/qrouton", "--linear-issue"}
			})
			got := must[*qroutonv1.SettingsServiceInstallLinearResponse](t)(qroutonv1.NewSettingsServiceClient(hello(t, b.p)).InstallLinear(t.Context(), &qroutonv1.SettingsServiceInstallLinearRequest{})).GetLinear()
			if got.GetPath() != lineartools.ConfigPath || !strings.Contains(got.GetSnippet(), "--linear-issue") || got.GetReplaces() || got.GetError() != "" {
				t.Fatalf("InstallLinear = %v", got)
			}
			holds(t, config.ExpandHome(lineartools.ConfigPath), "--linear-issue")
		}},
		{"FirstRun.ThoughtsDefault", func(t *testing.T) {
			b := serveBench(t, nil)
			got := must[*qroutonv1.FirstRunServiceThoughtsDefaultResponse](t)(qroutonv1.NewFirstRunServiceClient(hello(t, b.p)).ThoughtsDefault(t.Context(), &qroutonv1.FirstRunServiceThoughtsDefaultRequest{Root: "/srv/sessions"})).GetThoughts()
			if want := config.DefaultThoughtsRoot("/srv/sessions"); got != want || want == "" {
				t.Fatalf("ThoughtsDefault = %q, want %q", got, want)
			}
		}},
	}
}
