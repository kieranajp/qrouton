package api

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"testing"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/api/pagejson"
	"github.com/kieranajp/qrouton/internal/api/pagetest"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/placement"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/ticket"
	"google.golang.org/grpc/codes"
	"google.golang.org/protobuf/proto"
)

// Catches a schema edit to a setup message that changes a key or value the
// page reads or sends: the edit fails until its golden changes in review.
func TestEverySetupMessagePageJSONMatchesItsFrozenGolden(t *testing.T) {
	for name, message := range map[string]proto.Message{
		"SettingsView":      &qroutonv1.SettingsView{},
		"SettingsInput":     &qroutonv1.SettingsInput{},
		"SaveResult":        &qroutonv1.SaveResult{},
		"GitHubStatus":      &qroutonv1.GitHubStatus{},
		"LinearView":        &qroutonv1.LinearView{},
		"FirstRunInput":     &qroutonv1.FirstRunInput{},
		"FirstRunResult":    &qroutonv1.FirstRunResult{},
		"PickerFields":      &qroutonv1.PickerFields{},
		"PickerInput":       &qroutonv1.PickerInput{},
		"DraftInput":        &qroutonv1.DraftInput{},
		"TicketFields":      &qroutonv1.TicketFields{},
		"AssemblySeed":      &qroutonv1.AssemblySeed{},
		"BranchList":        &qroutonv1.BranchList{},
		"PlacementView":     &qroutonv1.PlacementView{},
		"ProfilesView":      &qroutonv1.ProfilesView{},
		"ProfileInput":      &qroutonv1.ProfileInput{},
		"ProfileSuggestion": &qroutonv1.ProfileSuggestion{},
		"ProfileStatus":     &qroutonv1.ProfileStatus{},
	} {
		t.Run(name, func(t *testing.T) {
			pagetest.FillProto(message)
			pagetest.Golden(t, filepath.Join("testdata", "pagejson", name+".json"), pagejson.Marshal(message))
		})
	}
}

// Catches a mapper or schema edit that changes a key or value the page reads
// from a setup reply built from another package's type, such as RepoSelection's
// untagged Go field names or a runner's profileLabel.
func TestEveryMappedSetupReplyPageJSONMatchesTheGoType(t *testing.T) {
	runnerOf, problem, outcome := filled[assembly.Runner](), filled[assembly.Problem](), filled[placement.Outcome]()
	repo, selection := filled[github.Repo](), filled[session.RepoSelection]()
	for _, tc := range []struct {
		name string
		got  json.RawMessage
		want any
	}{
		{"Assembly.Runners", pagejson.List(each([]assembly.Runner{runnerOf}, runner)), []assembly.Runner{runnerOf}},
		{"Assembly.Check", pagejson.List(each([]assembly.Problem{problem}, draftProblem)), []assembly.Problem{problem}},
		{"Repositories.Cached", pagejson.List(each([]github.Repo{repo}, repository)), []github.Repo{repo}},
		{"Repositories.Select", pagejson.List(each([]session.RepoSelection{selection}, repoSelection)), []session.RepoSelection{selection}},
		{"Placement.Move", pagejson.List(each([]placement.Outcome{outcome}, placementOutcome)), []placement.Outcome{outcome}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			want, err := json.Marshal(tc.want)
			if err != nil {
				t.Fatal(err)
			}
			pagetest.Same(t, tc.got, want)
		})
	}
}

// Catches a schema edit that refuses, or misreads, an input exactly as the page
// sends it: each sample is the object the page's own code builds.
func TestEveryInputThePageSendsParsesStrictly(t *testing.T) {
	for _, tc := range []struct {
		name string
		sent string
		into proto.Message
		want proto.Message
	}{
		{"Assembly.Create", `{"name":"Tidy","branchDescription":"tidy-up","entropy":"4f3a","description":"why","ticket":"","prefix":"feat","mode":"rpi","runner":"claude","profile":"work","repos":[{"id":"acme/api","role":"editing","base":"main"}]}`,
			&qroutonv1.DraftInput{}, &qroutonv1.DraftInput{Name: "Tidy", BranchDescription: "tidy-up", Entropy: "4f3a", Description: "why", Prefix: "feat",
				Mode: "rpi", Runner: "claude", Profile: "work", Repos: []*qroutonv1.RepoPick{{Id: "acme/api", Role: "editing", Base: "main"}}}},
		{"Assembly.Preview", `{"name":"Tidy","branchDescription":"tidy-up","ticket":"","entropy":"4f3a","prefix":"feat"}`,
			&qroutonv1.DraftInput{}, &qroutonv1.DraftInput{Name: "Tidy", BranchDescription: "tidy-up", Entropy: "4f3a", Prefix: "feat"}},
		{"Picker.Confirm", `{"repos":[{"id":"acme/web","role":"reference","base":""}],"upgrades":["acme/api"]}`,
			&qroutonv1.PickerInput{}, &qroutonv1.PickerInput{Repos: []*qroutonv1.RepoPick{{Id: "acme/web", Role: "reference"}}, Upgrades: []string{"acme/api"}}},
		{"Settings.Save", `{"orgs":["acme"],"root":"~/sessions","editor":"code --wait","launch":"","stickers":[{"id":"a1","colour":"red","symbol":"star","label":"Hot"}],"chime":true,"uiScale":110,"thoughts":{"default":"~/thoughts","roots":[{"id":"team","path":"/srv/team","orgs":"acme, beta"}]}}`,
			&qroutonv1.SettingsInput{}, &qroutonv1.SettingsInput{Orgs: []string{"acme"}, Root: "~/sessions", Editor: "code --wait",
				Stickers: []*qroutonv1.Sticker{{Id: "a1", Colour: "red", Symbol: "star", Label: "Hot"}}, Chime: true, UiScale: 110,
				Thoughts: &qroutonv1.ThoughtsInput{DefaultRoot: "~/thoughts", Roots: []*qroutonv1.ThoughtsRow{{Id: "team", Path: "/srv/team", Orgs: "acme, beta"}}}}},
		{"FirstRun.Save", `{"orgs":["acme"],"root":"~/sessions","thoughts":""}`,
			&qroutonv1.FirstRunInput{}, &qroutonv1.FirstRunInput{Orgs: []string{"acme"}, Root: "~/sessions"}},
		{"Profiles.Add", `{"runner":"claude","label":"Work","dir":"~/.claude-work"}`,
			&qroutonv1.ProfileInput{}, &qroutonv1.ProfileInput{Runner: "claude", Label: "Work", Dir: "~/.claude-work"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if err := pagejson.Unmarshal(json.RawMessage(tc.sent), tc.into); err != nil {
				t.Fatalf("the page's input was refused: %v", err)
			}
			if !proto.Equal(tc.into, tc.want) {
				t.Fatalf("the page's input parsed as %v, want %v", tc.into, tc.want)
			}
			extra := json.RawMessage(tc.sent[:len(tc.sent)-1] + `,"stray":1}`)
			if err := pagejson.Unmarshal(extra, proto.Clone(tc.into)); err == nil {
				t.Fatal("an input with a key the schema lacks was accepted")
			}
		})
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
