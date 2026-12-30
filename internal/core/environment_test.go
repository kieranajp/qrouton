package core

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"sync/atomic"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
)

const shellTakes = 500 * time.Millisecond

// slowShell supplies an environment, with gh on its PATH, after shellTakes. With
// hang it never does. It answers how often it was asked, and a stop.
func slowShell(t *testing.T, hang bool) (asked *atomic.Int32, stop context.CancelFunc) {
	t.Helper()
	bin := t.TempDir()
	if err := os.WriteFile(filepath.Join(bin, "gh"), []byte("#!/bin/sh\necho gho_shell\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", t.TempDir()+":/usr/bin:/bin")
	t.Setenv("GITHUB_TOKEN", "")
	ctx, stop := context.WithCancel(context.Background())
	t.Cleanup(func() { stop(); environ.Reset() })
	asked = &atomic.Int32{}
	after := shellTakes
	if hang {
		after = time.Hour
	}
	environ.Install(ctx, func(ctx context.Context) ([]string, error) {
		asked.Add(1)
		select {
		case <-time.After(after):
			return []string{"PATH=" + bin + ":/usr/bin:/bin", "HOME=" + bin}, nil
		case <-ctx.Done():
			return nil, ctx.Err()
		}
	})
	return asked, stop
}

func hasTimeLeft(ctx context.Context, limit time.Duration) bool {
	deadline, ok := ctx.Deadline()
	return !ok || time.Until(deadline) > limit-shellTakes/2
}

// Catches a slow shell using up the time that gh, GitHub or a sign-in check is
// given, which reads as being signed out.
func TestASlowShellDoesNotCountAgainstGitHubOrAProfile(t *testing.T) {
	t.Run("settings", func(t *testing.T) {
		slowShell(t, false)
		s := testSettings(t, &config.Config{}, nil, nil, nil)
		inTime := false
		s.checkToken = func(ctx context.Context, token string) (github.TokenCheck, string) {
			inTime = hasTimeLeft(ctx, githubCheckTimeout)
			return github.TokenValid, token
		}
		if got := s.GitHubStatus(t.Context()); got.State != string(github.CredentialCLI) || got.Login != "gho_shell" || !inTime {
			t.Fatalf("GitHub status = %+v, asked in time %v", got, inTime)
		}
	})
	t.Run("profiles", func(t *testing.T) {
		slowShell(t, false)
		profiles, boot := testProfiles(t, &config.Config{})
		inTime := atomic.Bool{}
		boot.probe = func(ctx context.Context, _ string, _ config.RunnerProfile) launch.SignIn {
			_ = environ.Environ()
			inTime.Store(hasTimeLeft(ctx, profileProbeTimeout))
			return launch.SignIn{State: launch.SignInSignedIn}
		}
		if got, err := profiles.Status(t.Context()); err != nil || len(got) == 0 || got[0].State != string(launch.SignInSignedIn) || !inTime.Load() {
			t.Fatalf("sign-in status = %+v, %v, probed in time %v", got, err, inTime.Load())
		}
	})
	t.Run("dashboard and repositories", func(t *testing.T) {
		slowShell(t, false)
		previous := dashboardTimeout
		dashboardTimeout = shellTakes * 3 / 4
		defer func() { dashboardTimeout = previous }()
		if state, token := liveDashboardAPI(nil).credential(t.Context()); state != github.CredentialCLI || token != "gho_shell" {
			t.Fatalf("the dashboard's credential is %q", state)
		}
		if token, err := liveGitHub().token(t.Context()); err != nil || token != "gho_shell" {
			t.Fatalf("the repositories' token = %v", err)
		}
	})
}

// Catches a repository refresh that outlives its cancellation because a shell hangs.
func TestAGitHubTokenIsNotWaitedForOnceItsCallerHasGone(t *testing.T) {
	slowShell(t, true)
	ctx, cancel := context.WithTimeout(t.Context(), 100*time.Millisecond)
	defer cancel()
	if _, err := liveGitHub().token(ctx); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("a token nobody waits for = %v", err)
	}
}

// Catches a browser start that gives its agent the environment of an earlier
// one, picks its runner before it has any, or outlasts a stop.
func TestAStartRefreshesTheEnvironmentFirst(t *testing.T) {
	f := newStartFixture(t)
	asked, stop := slowShell(t, false)
	var before []int32
	list := f.core.Assembly.runners
	f.core.Assembly.runners = func() ([]assembly.Runner, error) {
		if _, err := environ.LookPath("gh"); err != nil {
			t.Error("the runner was picked in the environment the daemon started with")
		}
		before = append(before, asked.Load())
		return list()
	}
	for range 2 {
		if _, err := f.core.Assembly.Start(t.Context(), validStart()); err != nil {
			t.Fatal(err)
		}
	}
	if !slices.Equal(before, []int32{1, 2}) {
		t.Fatalf("the shell had run %v times as each runner was picked", before)
	}
	unknown := validStart()
	unknown.Repo = "acme/unknown"
	for _, req := range []StartRequest{{Repo: "nowhere"}, unknown} {
		if _, err := f.core.Assembly.Start(t.Context(), req); err == nil || asked.Load() != 2 {
			t.Fatalf("a start that cannot succeed = %v, after the shell ran %d times", err, asked.Load())
		}
	}
	stop()
	if _, err := f.core.Assembly.Start(t.Context(), validStart()); !errors.Is(err, ErrShuttingDown) {
		t.Fatalf("a start during a stop = %v", err)
	}
}

// Catches a call that waits for a hung shell while it holds what a stop, a
// status or another launch needs.
func TestWaitingForTheEnvironmentHoldsNoLock(t *testing.T) {
	f := newStartFixture(t)
	writeConfigFile(t, f.cfg)
	sessionDir(t, f.root, "octopus")
	_, stop := slowShell(t, true)
	waiting := map[string]func() error{
		"show":     func() error { return f.core.Sessions.Show("octopus") },
		"reload":   func() error { return f.core.Sessions.Reload("octopus") },
		"switch":   func() error { return f.core.Sessions.SwitchProfile("octopus", "work") },
		"clean up": func() error { return f.core.Sessions.Cleanup("octopus") },
		"open":     func() error { return f.core.OpenSession(filepath.Join(f.root, "octopus"), true) },
		"create":   func() error { return f.core.Assembly.Create(&qroutonv1.DraftInput{Name: "new"}) },
		"save": func() error {
			_, err := f.core.Settings.Save(settingsInput(f.cfg))
			return err
		},
	}
	type ended struct {
		what string
		err  error
	}
	results := make(chan ended, len(waiting))
	for what, call := range waiting {
		go func() { results <- ended{what, call()} }()
	}
	time.Sleep(200 * time.Millisecond)
	free := make(chan error, 1)
	go func() {
		free <- errors.Join(f.cfg.Transact(func(*config.Config) error { return nil }),
			f.core.HandOver(func(func() (string, string)) error { return nil }))
	}()
	select {
	case err := <-free:
		if err != nil || f.core.Working() {
			t.Fatalf("a handover while calls wait = %v, working %v", err, f.core.Working())
		}
	case <-time.After(5 * time.Second):
		t.Fatal("a lock is held while the shell hangs")
	}
	if len(results) != 0 {
		t.Fatalf("%+v did not wait for the environment", <-results)
	}
	stop()
	for range waiting {
		if got := <-results; !errors.Is(got.err, ErrShuttingDown) {
			t.Errorf("%s ended by a stop = %v", got.what, got.err)
		}
	}
}

// Catches a ticket keeping its launcher, which holds up every other launch,
// waiting for a shell that hangs, and its session never being shown afterwards.
func TestATicketIsAnsweredWithoutWaitingForTheEnvironment(t *testing.T) {
	f := newStartFixture(t)
	root := sessionDir(t, f.root, "octopus")
	if err := session.WriteManifest(root, session.Manifest{Slug: "octopus", TicketURL: "https://linear.app/issue/LIF-2841"}); err != nil {
		t.Fatal(err)
	}
	slowShell(t, true)
	answered := make(chan error, 1)
	go func() {
		outcome, err := f.core.Offer("LIF-2841", "")
		if outcome != assembly.OutcomeExisting {
			err = errors.Join(err, errors.New("answered "+outcome))
		}
		answered <- err
	}()
	select {
	case err := <-answered:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(5 * time.Second):
		t.Fatal("the ticket waited for the shell")
	}
	if f.core.Working() || f.core.Sessions.BySlug("octopus") != nil {
		t.Fatal("the session was shown without an environment")
	}
	replaced := func(func() (string, string)) error {
		t.Error("a daemon that owes a ticket its session was replaced")
		return nil
	}
	if err := f.core.Replace(StopWork, replaced); !errors.Is(err, ErrHostBusy) {
		t.Fatalf("replacing it = %v", err)
	}
	environ.Use(os.Environ())
	waitFor(t, "the ticket's session", func() bool { return f.core.Sessions.BySlug("octopus") != nil })
}

// Catches a ticket that has its session shown by a daemon that is stopping.
func TestATicketIsRefusedOnceStartsAreCancelled(t *testing.T) {
	f := newStartFixture(t)
	if err := session.WriteManifest(sessionDir(t, f.root, "octopus"), session.Manifest{Slug: "octopus", TicketURL: "https://linear.app/issue/LIF-2841"}); err != nil {
		t.Fatal(err)
	}
	slowShell(t, true)
	f.core.CancelStarts()
	if _, err := f.core.Offer("LIF-2841", ""); !errors.Is(err, ErrShuttingDown) {
		t.Fatalf("a ticket during a stop = %v", err)
	}
}

// Catches a daemon that starts at login running the user's shell to ask GitHub
// about sessions nobody is looking at, and one that never asks afterwards.
func TestTheDashboardWaitsForTheEnvironmentOrAWindow(t *testing.T) {
	for name, tc := range map[string]struct {
		release func(b *testBoard, window *atomic.Bool)
	}{
		"an environment": {func(*testBoard, *atomic.Bool) { environ.Use([]string{"PATH=/usr/bin"}) }},
		"a window": {func(b *testBoard, window *atomic.Bool) {
			window.Store(true)
			b.Arrived()
		}},
	} {
		t.Run(name, func(t *testing.T) {
			slowShell(t, true)
			b := newTestBoard(t)
			var window atomic.Bool
			b.attached = window.Load
			b.start(t.Context())
			b.Refresh()
			b.Arrived()
			time.Sleep(200 * time.Millisecond)
			if b.emits.Load() != 0 {
				t.Fatal("the dashboard was refreshed with no window and no environment")
			}
			tc.release(b, &window)
			b.waitFor(t, "the refresh that was held back", func(DashboardStatus) bool { return true })
		})
	}
}
