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

	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/launch"
)

const shellTakes = 700 * time.Millisecond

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
			inTime.Store(hasTimeLeft(ctx, profileProbeTimeout))
			return launch.SignIn{State: launch.SignInSignedIn}
		}
		if got, err := profiles.Status(t.Context()); err != nil || len(got) == 0 || got[0].State != string(launch.SignInSignedIn) || !inTime.Load() {
			t.Fatalf("sign-in status = %+v, %v, probed in time %v", got, err, inTime.Load())
		}
	})
	t.Run("dashboard and repositories", func(t *testing.T) {
		slowShell(t, false)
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
