package desktop

import (
	"context"
	"errors"
	"slices"
	"strings"
	"sync"
	"testing"
	"testing/synctest"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

// scriptedReviver starts daemons from a function and finds the one named.
type scriptedReviver struct {
	mu      sync.Mutex
	serving string
	starts  int
	start   func(n int) (string, error)
}

func (s *scriptedReviver) Find() (string, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.serving, s.serving != ""
}

func (s *scriptedReviver) Revive(context.Context) (string, error) {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.starts++
	return s.start(s.starts)
}

// hosted is a daemon in this process, on a socket a window can dial.
func hosted(t *testing.T) (*adapterWorkbench, *api.InProcess) {
	t.Helper()
	opts, boot := testOptions(t)
	opts.Config = &config.Config{Root: opts.Root}
	r := newFakeRenderer()
	kernel := testWorkbench(t, r, &opts)
	served, err := serverOf(kernel)(opts.Socket, "")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(served.Close)
	if err := served.ServeUnix(workbench.GRPCPath(opts.Socket)); err != nil {
		t.Fatal(err)
	}
	return &adapterWorkbench{kernel: kernel, r: r, boot: boot, opts: opts}, served
}

// Catches a window frozen on a daemon that has died: it must reach the next
// one, on a page that no longer shows the old one's sessions and terminals.
func TestAWindowMovesToTheNextDaemon(t *testing.T) {
	t.Parallel()
	first, dying := hosted(t)
	second, _ := hosted(t)
	for _, a := range []*adapterWorkbench{first, second} {
		if err := a.kernel.OpenSession(a.opts.SessionRoot, false); err != nil {
			t.Fatal(err)
		}
	}
	r := newFakeRenderer()
	reviver := &scriptedReviver{start: func(int) (string, error) { return second.opts.Socket, nil }}
	link := newDaemonLink(first.opts.Socket, reviver, func(text string) { r.Alert("", text) }, func() { r.Reload(mainWindowName) })
	in, err := dialDaemon(link, "", r.Emit, newLocalClient(r, first.boot, nil))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(in.Close)
	waitFor(t, "the first daemon's session", func() bool { return *in.chrome.target() == "octopus" })
	id := first.kernel.Windows.Terminals("octopus")[0].ID
	if again := second.kernel.Windows.Terminals("octopus")[0].ID; again != id {
		t.Fatalf("the daemons name their terminals %s and %s, so nothing here is reused", id, again)
	}
	if err := in.terminals.start(id, 80, 24); err != nil {
		t.Fatal(err)
	}

	dying.Close()
	waitFor(t, "the page to load again", func() bool {
		r.mu.Lock()
		defer r.mu.Unlock()
		return slices.Equal(r.reloaded, []string{mainWindowName})
	})
	if in.terminals.mounting(id) != nil {
		t.Fatal("the window still drives the old daemon's terminal")
	}
	if err := second.kernel.OpenSession(sessionDir(t, second.opts.Root, "kraken"), false); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the new daemon's session", func() bool { return *in.chrome.target() == "kraken" })
	if r.mu.Lock(); reviver.starts != 1 || len(r.alerts) != 0 {
		t.Errorf("%d daemons started, alerts %v", reviver.starts, r.alerts)
	}
	r.mu.Unlock()
	wiringOf(second.kernel).remote.Notice("older build")
	waitFor(t, "the daemon's notice", func() bool {
		r.mu.Lock()
		defer r.mu.Unlock()
		return slices.Equal(r.alerts, []string{"older build"})
	})
}

var daemonGone = status.Error(codes.Unavailable, "connection refused")

// Catches a daemon that crashes as it boots being started for ever, the user
// never hearing why, and a window that then ignores the daemon they start.
func TestAWindowStopsStartingADaemonThatKeepsCrashing(t *testing.T) {
	t.Parallel()
	for name, tc := range map[string]struct {
		start func(int) (string, error)
		says  string
	}{
		"never boots":       {func(int) (string, error) { return "", errors.New("see /tmp/daemon.log") }, "see /tmp/daemon.log"},
		"dies once serving": {func(int) (string, error) { return "/s/short-lived.sock", nil }, crashingDaemonAlert},
	} {
		t.Run(name, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				var alerts []string
				reviver := &scriptedReviver{start: tc.start}
				link := newDaemonLink("/s/old.sock", reviver, func(text string) { alerts = append(alerts, text) }, func() {})
				link.attached()
				for range 20 {
					link.recover(t.Context(), daemonGone)
					if link.path() == "/s/short-lived.sock" && !link.gaveUp {
						link.attached()
					}
				}
				if reviver.starts != maxRevivals || len(alerts) != 1 || !strings.Contains(alerts[0], tc.says) {
					t.Fatalf("%d daemons started and the user heard %q", reviver.starts, alerts)
				}
				reviver.serving = "/s/users.sock"
				link.recover(t.Context(), daemonGone)
				if link.path() != "/s/users.sock" {
					t.Fatalf("the window ignored the daemon the user started, and dials %s", link.path())
				}
				link.attached()
				time.Sleep(steadyAfter)
				reviver.serving = ""
				link.recover(t.Context(), daemonGone)
				if reviver.starts != maxRevivals+1 {
					t.Fatal("a daemon that held for a while did not earn another start")
				}
			})
		})
	}
}

// Catches a window undoing the user's stop, whether it had been attached for a
// second or an hour, saying so more than once, or ignoring the next daemon.
func TestAStoppedDaemonStaysStopped(t *testing.T) {
	t.Parallel()
	synctest.Test(t, func(t *testing.T) {
		var alerts []string
		reviver := &scriptedReviver{start: func(int) (string, error) { return "/s/unwanted.sock", nil }}
		link := newDaemonLink("/s/old.sock", reviver, func(text string) { alerts = append(alerts, text) }, func() {})
		for round, next := range []string{"/s/next.sock", "/s/last.sock"} {
			link.attached()
			time.Sleep(2 * steadyAfter)
			link.stopped()
			for range 5 {
				link.recover(t.Context(), daemonGone)
				link.stopped()
			}
			if reviver.starts != 0 || len(alerts) != round+1 || alerts[round] != stoppedDaemonAlert {
				t.Fatalf("after stop %d, %d daemons started and the user heard %q", round+1, reviver.starts, alerts)
			}
			reviver.serving = next
			link.recover(t.Context(), daemonGone)
			if link.path() != next {
				t.Fatalf("the window ignored the daemon the user started, and dials %s", link.path())
			}
			reviver.serving = ""
		}
		link.attached()
		link.recover(t.Context(), daemonGone)
		if reviver.starts != 1 {
			t.Fatal("the window will not revive a daemon that died after the stopped one")
		}
	})
}

// Catches a window between streams at the stop, which the launcher tells instead.
func TestAStoppedDaemonStaysStoppedForAWindowBetweenStreams(t *testing.T) {
	t.Parallel()
	synctest.Test(t, func(t *testing.T) {
		var alerts []string
		reviver := &scriptedReviver{start: func(int) (string, error) { return "", api.ErrWorkbenchStopped }}
		link := newDaemonLink("/s/old.sock", reviver, func(text string) { alerts = append(alerts, text) }, func() {})
		link.attached()
		for range 5 {
			link.recover(t.Context(), daemonGone)
		}
		if reviver.starts != 1 || len(alerts) != 1 || alerts[0] != stoppedDaemonAlert {
			t.Fatalf("after %d tries the user heard %q", reviver.starts, alerts)
		}
	})
}

// Catches a daemon that goes before its window has heard why.
func TestAStoppedDaemonStaysStoppedForAnAttachedWindow(t *testing.T) {
	t.Parallel()
	first, stopping := hosted(t)
	second, _ := hosted(t)
	r := newFakeRenderer()
	reviver := &scriptedReviver{start: func(int) (string, error) { return second.opts.Socket, nil }}
	link := newDaemonLink(first.opts.Socket, reviver, func(text string) { r.Alert("", text) }, func() { r.Reload(mainWindowName) })
	in, err := dialDaemon(link, "", r.Emit, newLocalClient(r, first.boot, nil))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(in.Close)

	stopping.Stop()
	waitFor(t, "the window to say so", func() bool {
		r.mu.Lock()
		defer r.mu.Unlock()
		return slices.Equal(r.alerts, []string{stoppedDaemonAlert})
	})
	time.Sleep(10 * resubscribeDelay)
	reviver.mu.Lock()
	if reviver.starts != 0 {
		t.Fatalf("the window started %d daemons", reviver.starts)
	}
	reviver.serving = second.opts.Socket
	reviver.mu.Unlock()
	waitFor(t, "the window to take the next daemon", func() bool {
		r.mu.Lock()
		defer r.mu.Unlock()
		return slices.Equal(r.reloaded, []string{mainWindowName})
	})
}

// Catches a window that starts daemons when it only lost its stream, or hammers
// one it cannot speak to without saying so.
func TestAWindowStartsNothingWhileADaemonServes(t *testing.T) {
	t.Parallel()
	synctest.Test(t, func(t *testing.T) {
		var alerts []string
		reviver := &scriptedReviver{serving: "/s/live.sock"}
		link := newDaemonLink("/s/old.sock", reviver, func(text string) { alerts = append(alerts, text) }, func() {})
		link.recover(t.Context(), status.Error(codes.ResourceExhausted, "behind"))
		if link.path() != "/s/old.sock" {
			t.Fatal("a slow reader moved to another daemon")
		}
		for range maxRevivals + 2 {
			link.recover(t.Context(), daemonGone)
		}
		if link.path() != "/s/live.sock" || len(alerts) != 0 {
			t.Fatalf("the window dials %s after %q", link.path(), alerts)
		}
		started := time.Now()
		for range 2 {
			link.recover(t.Context(), status.Error(codes.FailedPrecondition, "another protocol"))
		}
		if len(alerts) != 1 || alerts[0] != incompatibleDaemonAlert || time.Since(started) < 2*searchInterval {
			t.Fatalf("an incompatible daemon gave alerts %q after %v", alerts, time.Since(started))
		}
	})
}

// Catches the window left behind waiting out the grace period before a launch
// on the host reaches it.
func TestANormalQuitHandsTheHostToTheNextWindow(t *testing.T) {
	t.Parallel()
	a, _ := hosted(t)
	window := func() *workbenchClient {
		r := newFakeRenderer()
		in, err := dialDaemon(newDaemonLink(a.opts.Socket, nil, nil, nil), "", r.Emit, newLocalClient(r, a.boot, nil))
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(in.Close)
		return in
	}
	quitting, next := window(), window()
	quitting.Close()
	if err := a.kernel.OpenSession(sessionDir(t, a.opts.Root, "kraken"), false); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the next window to follow the launch", func() bool { return *next.chrome.target() == "kraken" })
}

// Catches a window opened without a terminal that never passes on what the
// daemon had to say to the launch.
func TestNoticesReachTheWindow(t *testing.T) {
	t.Parallel()
	r := newFakeRenderer()
	opts, _ := testOptions(t)
	opts.Notices = []string{"older build", "new root waits"}
	startWorkbench(t, r, testWorkbench(t, r, &opts), opts)
	<-r.opened
	waitFor(t, "the notices", func() bool {
		r.mu.Lock()
		defer r.mu.Unlock()
		return len(r.alerts) == 1 && strings.Contains(r.alerts[0], "older build") && strings.Contains(r.alerts[0], "new root waits")
	})
}
