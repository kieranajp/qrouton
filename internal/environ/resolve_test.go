package environ

import (
	"context"
	"errors"
	"slices"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"
)

var errShell = errors.New("no shell")

// shell is a Resolver that answers when told to.
type shell struct {
	asked  atomic.Int32
	answer chan error
	env    []string
}

func install(t *testing.T) (*shell, context.CancelFunc) {
	t.Helper()
	s := &shell{answer: make(chan error), env: []string{"QR_WHO=shell"}}
	ctx, cancel := context.WithCancel(context.Background())
	t.Cleanup(func() { cancel(); Reset() })
	Use([]string{"QR_WHO=systemd"})
	Install(ctx, func(ctx context.Context) ([]string, error) {
		s.asked.Add(1)
		select {
		case err := <-s.answer:
			return s.env, err
		case <-ctx.Done():
			return nil, ctx.Err()
		}
	})
	return s, cancel
}

func answered() bool {
	select {
	case <-Answered():
		return true
	default:
		return false
	}
}

func who() string { value, _ := Lookup(Now(), "QR_WHO"); return value }

// Catches a shell run before anything needs it or once per lookup, a lookup that
// does not wait for it, and Now waiting for it.
func TestTheFirstLookupsShareOneAttempt(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		s, _ := install(t)
		synctest.Wait()
		if s.asked.Load() != 0 || who() != "systemd" || answered() {
			t.Fatalf("before any need the shell ran %d times, for %q", s.asked.Load(), who())
		}
		got := make(chan string, 4)
		go func() { got <- Getenv("QR_WHO") }()
		go func() { value, _ := Lookup(Environ(), "QR_WHO"); got <- value }()
		go func() { value, _ := Lookup(Command(context.Background(), "x").Env, "QR_WHO"); got <- value }()
		go func() { _, _ = LookPath("x"); got <- who() }()
		synctest.Wait()
		if len(got) != 0 || who() != "systemd" {
			t.Fatalf("%d lookups did not wait", len(got))
		}
		s.answer <- nil
		for range cap(got) {
			if value := <-got; value != "shell" {
				t.Errorf("a lookup answered from %q", value)
			}
		}
		if s.asked.Load() != 1 || !answered() || Settle(t.Context()) != nil || s.asked.Load() != 1 {
			t.Fatalf("the shell ran %d times", s.asked.Load())
		}
	})
}

// Catches a hanging shell keeping a terminal's launch waiting, or its late
// answer replacing what the terminal brought.
func TestALaunchReleasesWhoeverWaits(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		s, _ := install(t)
		got := make(chan string, 1)
		go func() { got <- Getenv("QR_WHO") }()
		synctest.Wait()
		Use([]string{"QR_WHO=terminal"})
		if value := <-got; value != "terminal" {
			t.Fatalf("the lookup answered from %q", value)
		}
		synctest.Wait()
		if err := errors.Join(Settle(t.Context()), Refresh(t.Context())); err != nil || s.asked.Load() != 1 || who() != "terminal" {
			t.Fatalf("after the launch the shell ran %d times, for %q: %v", s.asked.Load(), who(), err)
		}
	})
}

// Catches a shell that will not be cancelled replacing a launch's environment
// once it does answer, and one that keeps a daemon from stopping.
func TestAnAnswerNobodyWantsAnyMoreIsDropped(t *testing.T) {
	for name, end := range map[string]func(stop func()){
		"a launch": func(func()) { Use([]string{"QR_WHO=terminal"}) },
		"a stop":   func(stop func()) { stop() },
	} {
		t.Run(name, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				ctx, stop := context.WithCancel(context.Background())
				defer Reset()
				Use([]string{"QR_WHO=systemd"})
				answer := make(chan struct{})
				Install(ctx, func(context.Context) ([]string, error) {
					<-answer
					return []string{"QR_WHO=shell"}, nil
				})
				waited := make(chan struct{})
				go func() { _ = Settle(context.Background()); close(waited) }()
				synctest.Wait()
				end(stop)
				<-waited
				before := who()
				close(answer)
				synctest.Wait()
				if who() != before || before == "shell" {
					t.Fatalf("a late answer turned %q into %q", before, who())
				}
				stop()
			})
		})
	}
}

// Catches each of several lookups waiting out the same broken shell, a lookup that
// retries it while its caller may hold a lock, and a shell never tried again.
func TestAFailureIsRetriedOnlyAfterAPause(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		s, _ := install(t)
		settled := make(chan error, 1)
		settle := func(by func(context.Context) error) { settled <- by(context.Background()) }
		go settle(Settle)
		s.env = []string{"QR_WHO=fallback"}
		s.answer <- errShell
		if err := <-settled; err != nil || who() != "fallback" || !answered() {
			t.Fatalf("after the failure = %q, %v", who(), err)
		}
		time.Sleep(retryPause - time.Second)
		if err := errors.Join(Settle(t.Context()), Refresh(t.Context())); err != nil || s.asked.Load() != 1 {
			t.Fatalf("within the pause the shell ran %d times: %v", s.asked.Load(), err)
		}
		time.Sleep(time.Second)
		if Getenv("QR_WHO") != "fallback" || s.asked.Load() != 1 {
			t.Fatal("a plain lookup retried the shell")
		}
		go settle(Settle)
		s.env = []string{"QR_WHO=shell"}
		s.answer <- nil
		if err := <-settled; err != nil || who() != "shell" {
			t.Fatalf("after the retry = %q, %v", who(), err)
		}
	})
}

// Catches a refresh that leaves a dead agent's socket in use, one that holds up
// lookups, and one whose failure loses an environment that works.
func TestARefreshReplacesOnlyWithSomethingBetter(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		s, _ := install(t)
		refreshed := make(chan error, 1)
		refresh := func() { refreshed <- Refresh(context.Background()) }
		go refresh()
		s.answer <- nil
		if err := <-refreshed; err != nil || who() != "shell" {
			t.Fatalf("the first refresh = %q, %v", who(), err)
		}
		s.env = []string{"QR_WHO=newer"}
		go refresh()
		synctest.Wait()
		if s.asked.Load() != 2 || Getenv("QR_WHO") != "shell" {
			t.Fatalf("during a refresh the shell ran %d times, for %q", s.asked.Load(), who())
		}
		s.answer <- nil
		if err := <-refreshed; err != nil || who() != "newer" {
			t.Fatalf("a refresh = %q, %v", who(), err)
		}
		s.env = []string{"QR_WHO=fallback"}
		go refresh()
		s.answer <- errShell
		if err := <-refreshed; err != nil || who() != "newer" {
			t.Fatalf("a failed refresh = %q, %v", who(), err)
		}
		if err := errors.Join(Refresh(t.Context()), Settle(t.Context())); err != nil || s.asked.Load() != 3 {
			t.Fatalf("within the pause the shell ran %d times: %v", s.asked.Load(), err)
		}
	})
}

// Catches a daemon that cannot stop until its shell has finished, and a caller
// that has gone still being waited on.
func TestAStopAndACallerThatLeavesEndTheWait(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		_, stop := install(t)
		leaving, leave := context.WithCancel(context.Background())
		left, stopped, looked := make(chan error, 1), make(chan error, 1), make(chan string, 1)
		go func() { left <- Settle(leaving) }()
		go func() { stopped <- Refresh(context.Background()) }()
		go func() { looked <- Getenv("QR_WHO") }()
		synctest.Wait()
		leave()
		if err := <-left; !errors.Is(err, context.Canceled) {
			t.Fatalf("a caller that left = %v", err)
		}
		synctest.Wait()
		if len(stopped)+len(looked) != 0 {
			t.Fatal("one caller leaving released the others")
		}
		stop()
		if err := <-stopped; !errors.Is(err, ErrStopped) {
			t.Fatalf("a stop = %v", err)
		}
		if value := <-looked; value != "systemd" {
			t.Fatalf("a lookup during the stop answered from %q", value)
		}
		if err := Settle(t.Context()); !errors.Is(err, ErrStopped) {
			t.Fatalf("a wait after the stop = %v", err)
		}
	})
}

// Catches a daemon that no Resolver serves being made to wait.
func TestWithNoResolverNothingWaits(t *testing.T) {
	t.Cleanup(Reset)
	Use([]string{"QR_WHO=launcher"})
	if err := errors.Join(Settle(t.Context()), Refresh(t.Context())); err != nil || !answered() || !slices.Equal(Environ(), Now()) {
		t.Fatalf("answered %v, %v", answered(), err)
	}
}
