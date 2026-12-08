package api

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/gittest"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/workbench"
	"go.uber.org/goleak"
	"google.golang.org/genproto/googleapis/rpc/errdetails"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/types/known/structpb"
)

// fakeLauncher boots /bin/cat as every agent and lists the runners it holds.
type fakeLauncher struct{ runners []assembly.Runner }

func (f *fakeLauncher) Agent(req core.AgentRequest) (core.AgentCommand, error) {
	return core.AgentCommand{Argv: []string{"/bin/cat"}, Env: os.Environ(), RunnerID: req.RunnerID, ProfileID: req.ProfileID}, nil
}
func (f *fakeLauncher) Shell(string) []string { return nil }
func (f *fakeLauncher) Document(string, string) (workbench.WindowOptions, error) {
	return workbench.WindowOptions{}, core.ErrNoEditorCommand
}
func (f *fakeLauncher) Runners() ([]assembly.Runner, error) { return f.runners, nil }
func (f *fakeLauncher) Signal(string)                       {}
func (f *fakeLauncher) SignInCommand(string, config.RunnerProfile) ([]string, error) {
	return nil, launch.ErrRunnerUnavailable
}
func (f *fakeLauncher) ProbeSignIn(context.Context, string, config.RunnerProfile) launch.SignIn {
	return launch.SignIn{State: launch.SignInUnknown}
}

// serveStarts serves a core whose cached repository list holds acme/api, with
// create standing in for session.Create when it is set.
func serveStarts(t *testing.T, runners []assembly.Runner, create func(context.Context, *config.Config, session.CreateRequest, session.ProgressFunc) (string, error)) (*InProcess, string) {
	t.Helper()
	p, root, _ := serveStartsOver(t, runners, create)
	return p, root
}

// serveStartsOver is serveStarts that also hands back the core it serves.
func serveStartsOver(t *testing.T, runners []assembly.Runner, create func(context.Context, *config.Config, session.CreateRequest, session.ProgressFunc) (string, error)) (*InProcess, string, *core.Core) {
	t.Helper()
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	if err := github.WriteRepoCache([]string{"acme"}, []github.Repo{
		{Org: "acme", Name: "api", SSHURL: gittest.Origin(t, "api"), DefaultBranch: "main"},
	}); err != nil {
		t.Fatal(err)
	}
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Remove(socket) })
	root := t.TempDir()
	hub := NewHub()
	kernel := core.New(core.Options{Root: root, Config: &config.Config{Root: root, Orgs: []string{"acme"}},
		Launcher: &fakeLauncher{runners: runners}, CreateSession: create}, &fakeClient{}, hub)
	p, err := Start(kernel, hub, socket, "test-build")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(p.Close)
	return p, root, kernel
}

var installed = []assembly.Runner{{ID: "claude", Installed: true}}

func validStartRequest(t *testing.T) *qroutonv1.SessionServiceStartRequest {
	t.Helper()
	context, err := structpb.NewValue(map[string]any{"errors": []any{"boom"}})
	if err != nil {
		t.Fatal(err)
	}
	return &qroutonv1.SessionServiceStartRequest{Repo: "acme/api", Path: "internal/foo", Commit: "abc1234",
		Prompt: "Tidy this package", Context: context}
}

// blockedCreate holds every create until its context ends, then runs the real one.
func blockedCreate(entered chan<- struct{}) func(context.Context, *config.Config, session.CreateRequest, session.ProgressFunc) (string, error) {
	return func(ctx context.Context, cfg *config.Config, req session.CreateRequest, progress session.ProgressFunc) (string, error) {
		entered <- struct{}{}
		<-ctx.Done()
		return session.Create(ctx, cfg, req, progress)
	}
}

func refusedWith(t *testing.T, err error, code codes.Code, reason string, sentinel error) {
	t.Helper()
	if status.Code(err) != code {
		t.Fatalf("%v: code %v, want %v", err, status.Code(err), code)
	}
	var reasons []string
	for _, detail := range status.Convert(err).Details() {
		if info, ok := detail.(*errdetails.ErrorInfo); ok {
			reasons = append(reasons, info.GetReason())
		}
	}
	if len(reasons) != 1 || reasons[0] != reason {
		t.Fatalf("%v: reasons %v, want %s", err, reasons, reason)
	}
	if !errors.Is(FromStatus(err), sentinel) {
		t.Fatalf("%v does not come back as %v", err, sentinel)
	}
}

// Catches a mapper that drops a field on its way to the core or back, such as
// the JSON context or the branch the session was cut on.
func TestStartOverTheWireAnswersTheSessionAndCarriesTheContext(t *testing.T) {
	p, root := serveStarts(t, installed, nil)
	got, err := qroutonv1.NewSessionServiceClient(hello(t, p)).Start(t.Context(), validStartRequest(t))
	if err != nil {
		t.Fatal(err)
	}
	if !regexp.MustCompile(`^cleanup-foo-[0-9a-f]{4}$`).MatchString(got.GetSession()) ||
		got.GetName() != "foo (api)" || got.GetBranch() != "chore/"+got.GetSession() {
		t.Fatalf("Start = %+v", got)
	}
	written, err := os.ReadFile(sessionpaths.StartContext(filepath.Join(root, got.GetSession())))
	if err != nil {
		t.Fatal(err)
	}
	if string(written) != `{"errors":["boom"]}` {
		t.Fatalf("context file = %q", written)
	}
}

// Catches a branch the mapper drops on the way in, and a taken one that reaches
// the client without its reason.
func TestAChosenBranchCrossesTheWireAndATakenOneIsRefusedAsBranchExists(t *testing.T) {
	p, _ := serveStarts(t, installed, nil)
	sessions := qroutonv1.NewSessionServiceClient(hello(t, p))
	req := validStartRequest(t)
	req.Branch = "feat/tidy-foo"
	got, err := sessions.Start(t.Context(), req)
	if err != nil || got.GetBranch() != "feat/tidy-foo" {
		t.Fatalf("Start = %+v, %v", got, err)
	}
	_, err = sessions.Start(t.Context(), req)
	refusedWith(t, err, codes.FailedPrecondition, "BRANCH_EXISTS", session.ErrBranchExists)
	req.Branch = "feat/a..b"
	_, err = sessions.Start(t.Context(), req)
	refusedWith(t, err, codes.InvalidArgument, "INVALID_REQUEST", core.ErrInvalidStart)
}

// Catches a name the mapper drops on the way in, and an invalid one that
// reaches the client without its reason.
func TestAChosenNameCrossesTheWireAndAnInvalidOneIsRefusedAsInvalidRequest(t *testing.T) {
	p, _ := serveStarts(t, installed, nil)
	sessions := qroutonv1.NewSessionServiceClient(hello(t, p))
	req := validStartRequest(t)
	req.Name = "Tidy foo"
	got, err := sessions.Start(t.Context(), req)
	if err != nil || got.GetName() != "Tidy foo" || got.GetBranch() != "chore/"+got.GetSession() {
		t.Fatalf("Start = %+v, %v", got, err)
	}
	req.Name = "a\x01b"
	_, err = sessions.Start(t.Context(), req)
	refusedWith(t, err, codes.InvalidArgument, "INVALID_REQUEST", core.ErrInvalidStart)
}

// Catches a start refusal that reaches a client as Unknown, or without the
// reason it branches on.
func TestEachStartRefusalCrossesTheWireWithItsReasonAndCode(t *testing.T) {
	entered := make(chan struct{}, 8)
	p, _ := serveStarts(t, installed, blockedCreate(entered))
	sessions := qroutonv1.NewSessionServiceClient(hello(t, p))

	bad := validStartRequest(t)
	bad.Repo = "api"
	_, err := sessions.Start(t.Context(), bad)
	refusedWith(t, err, codes.InvalidArgument, "INVALID_REQUEST", core.ErrInvalidStart)

	uncached := validStartRequest(t)
	uncached.Repo = "acme/web"
	_, err = sessions.Start(t.Context(), uncached)
	refusedWith(t, err, codes.InvalidArgument, "UNKNOWN_REPOSITORY", core.ErrUnknownRepository)

	results := make(chan error, 5)
	req := validStartRequest(t)
	for range 5 {
		go func() {
			for {
				_, err := sessions.Start(context.Background(), req)
				if status.Code(err) != codes.ResourceExhausted {
					results <- err
					return
				}
				time.Sleep(10 * time.Millisecond)
			}
		}()
	}
	arrives(t, entered, "no start ran")
	// A probe that queues holds a place until it times out; the pause lets a
	// waiter it bumped take that place back.
	deadline := time.Now().Add(10 * time.Second)
	for {
		ctx, cancel := context.WithTimeout(t.Context(), 100*time.Millisecond)
		_, err = sessions.Start(ctx, req)
		cancel()
		if status.Code(err) != codes.DeadlineExceeded || time.Now().After(deadline) {
			break
		}
		time.Sleep(50 * time.Millisecond)
	}
	refusedWith(t, err, codes.ResourceExhausted, "START_BUSY", core.ErrStartBusy)

	p.Core.CancelStarts()
	for range 5 {
		refusedWith(t, <-results, codes.Unavailable, "SHUTTING_DOWN", core.ErrShuttingDown)
	}
	_, err = sessions.Start(t.Context(), validStartRequest(t))
	refusedWith(t, err, codes.Unavailable, "SHUTTING_DOWN", core.ErrShuttingDown)
}

// Catches a missing runner reaching the client as Unknown, which it cannot tell
// from a broken clone.
func TestAStartWithNoRunnerCrossesTheWireAsNoRunner(t *testing.T) {
	p, _ := serveStarts(t, nil, nil)
	_, err := qroutonv1.NewSessionServiceClient(hello(t, p)).Start(t.Context(), validStartRequest(t))
	refusedWith(t, err, codes.FailedPrecondition, "NO_RUNNER", launch.ErrNoRunnerInstalled)
}

// Catches a status code that drifts from the one the spec gives each refusal.
func TestEachStartSentinelHasTheSpecsCode(t *testing.T) {
	for sentinel, code := range map[error]codes.Code{
		core.ErrInvalidStart:        codes.InvalidArgument,
		core.ErrUnknownRepository:   codes.InvalidArgument,
		core.ErrSessionExists:       codes.FailedPrecondition,
		session.ErrBranchExists:     codes.FailedPrecondition,
		launch.ErrNoRunnerInstalled: codes.FailedPrecondition,
		core.ErrStartBusy:           codes.ResourceExhausted,
		core.ErrShuttingDown:        codes.Unavailable,
	} {
		if got := status.Code(ToStatus(sentinel)); got != code {
			t.Errorf("%v = %v, want %v", sentinel, got, code)
		}
	}
}

// Catches Close waiting out a clone: the server waits for every handler, so a
// start must be cancelled before the server stops.
func TestCloseWithAStartInFlightReturns(t *testing.T) {
	defer goleak.VerifyNone(t, goleak.IgnoreCurrent())
	entered := make(chan struct{}, 1)
	p, root := serveStarts(t, installed, blockedCreate(entered))
	sessions, req := qroutonv1.NewSessionServiceClient(hello(t, p)), validStartRequest(t)
	done := make(chan error, 1)
	go func() {
		_, err := sessions.Start(context.Background(), req)
		done <- err
	}()
	arrives(t, entered, "the start never reached create")
	closed := make(chan struct{})
	go func() {
		p.Close()
		close(closed)
	}()
	select {
	case <-closed:
	case <-time.After(5 * time.Second):
		p.Core.CancelStarts()
		<-closed
		t.Fatal("Close waited on a start in flight")
	}
	if err := <-done; err == nil {
		t.Fatal("a start cancelled by Close succeeded")
	}
	entries, _ := os.ReadDir(root)
	for _, e := range entries {
		if e.Name() != ".mirrors" {
			t.Fatalf("the cancelled start left %s", e.Name())
		}
	}
}

// Catches a start refusal that took on an overlay classification: a missing
// browserStart profile is a setup fault the HTTP endpoint answers with 500,
// not the 409 a page's stale profile gets.
func TestAStartOnAMissingProfileStaysUnclassified(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	if err := github.WriteRepoCache([]string{"acme"}, []github.Repo{{Org: "acme", Name: "api", DefaultBranch: "main"}}); err != nil {
		t.Fatal(err)
	}
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Remove(socket) })
	root := t.TempDir()
	hub := NewHub()
	cfg := &config.Config{Root: root, Orgs: []string{"acme"}, BrowserStart: config.BrowserStart{Runner: "claude", Profile: "ghost"}}
	kernel := core.New(core.Options{Root: root, Config: cfg, Launcher: &fakeLauncher{runners: installed}}, &fakeClient{}, hub)
	p, err := Start(kernel, hub, socket, "test-build")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(p.Close)
	_, err = qroutonv1.NewSessionServiceClient(hello(t, p)).Start(context.Background(), validStartRequest(t))
	if status.Code(err) != codes.Unknown || len(status.Convert(err).Details()) != 0 {
		t.Fatalf("a start on a missing profile = %v with %v, want Unknown and no reason", err, status.Convert(err).Details())
	}
	if !strings.Contains(err.Error(), launch.ErrProfileUnavailable.Error()) {
		t.Fatalf("a start on a missing profile lost its text: %v", err)
	}
}
