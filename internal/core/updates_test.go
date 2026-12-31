package core

import (
	"context"
	"errors"
	"io"
	"net/http"
	"strings"
	"sync/atomic"
	"testing"
	"testing/synctest"
	"time"

	"github.com/kieranajp/qrouton/internal/updates"
)

// releases stands in for GitHub: it counts requests and answers with body, or
// fails when body is empty.
type releases struct {
	asked atomic.Int32
	body  atomic.Pointer[string]
}

func (r *releases) say(body string) { r.body.Store(&body) }

func (r *releases) RoundTrip(*http.Request) (*http.Response, error) {
	r.asked.Add(1)
	time.Sleep(time.Second)
	body := *r.body.Load()
	if body == "" {
		return nil, errors.New("offline")
	}
	return &http.Response{StatusCode: http.StatusOK, Header: http.Header{}, Body: io.NopCloser(strings.NewReader(body))}, nil
}

type updateWatch struct {
	*Updates
	releases *releases
	wanted   atomic.Bool
	events   chan UpdateState
}

// watchUpdates runs the check in a bubble whose clock moves only when it waits.
func watchUpdates(t *testing.T, version string, test func(*testing.T, *updateWatch)) {
	t.Helper()
	synctest.Test(t, func(t *testing.T) {
		w := &updateWatch{releases: &releases{}, events: make(chan UpdateState, 8)}
		w.releases.say(`{"tag_name":"v1.8.0","html_url":"https://example.com/v1.8.0"}`)
		w.wanted.Store(true)
		w.Updates = newUpdates(version, &http.Client{Transport: w.releases}, w.wanted.Load,
			emitFunc(func(_ string, payload any) { w.events <- payload.(UpdateState) }))
		ctx, cancel := context.WithCancel(context.Background())
		w.start(ctx)
		test(t, w)
		cancel()
		w.wait()
	})
}

func (w *updateWatch) after(t *testing.T, wait time.Duration, asked int32, why string) {
	t.Helper()
	time.Sleep(wait)
	synctest.Wait()
	if got := w.releases.asked.Load(); got != asked {
		t.Fatalf("%d requests, want %d: %s", got, asked, why)
	}
}

// Catches a request for every window that opens.
func TestUpdatesShareOneRequestBetweenClients(t *testing.T) {
	t.Parallel()
	watchUpdates(t, "1.7.0", func(t *testing.T, w *updateWatch) {
		w.after(t, 24*time.Hour, 0, "nobody has arrived")
		w.Arrived()
		w.after(t, time.Minute, 1, "the first client arrived")
		w.Arrived()
		w.after(t, time.Hour, 1, "the second client uses the first one's answer")
		w.after(t, 5*time.Hour, 2, "six hours have passed")
		want := UpdateState{Running: "1.7.0", Release: updates.Release{Version: "1.8.0", URL: "https://example.com/v1.8.0"}}
		got := w.State()
		got.Release.Command = ""
		if got != want {
			t.Fatalf("state = %+v, want %+v", got, want)
		}
		if len(w.events) != 1 {
			t.Fatalf("%d events for one change", len(w.events))
		}
	})
}

// Catches a daemon that no window asks for updates contacting GitHub.
func TestUpdatesNeverAskForAClientThatShowsNone(t *testing.T) {
	t.Parallel()
	watchUpdates(t, "1.7.0", func(t *testing.T, w *updateWatch) {
		w.wanted.Store(false)
		w.Arrived()
		w.after(t, 24*time.Hour, 0, "no client advertises updates")
	})
}

// Catches a daemon that goes on checking with nobody to tell, or never starts again.
func TestUpdatesStopWhenTheLastClientLeaves(t *testing.T) {
	t.Parallel()
	watchUpdates(t, "1.7.0", func(t *testing.T, w *updateWatch) {
		w.Arrived()
		w.after(t, time.Minute, 1, "the first client arrived")
		w.wanted.Store(false)
		w.after(t, 48*time.Hour, 1, "nobody is attached")
		w.wanted.Store(true)
		w.Arrived()
		w.after(t, time.Minute, 2, "a client came back")
		w.after(t, 6*time.Hour, 3, "the pace resumes")
	})
}

// Catches a source build being told that every release is newer.
func TestUpdatesNeverCheckABuildWithoutAVersion(t *testing.T) {
	t.Parallel()
	watchUpdates(t, "", func(t *testing.T, w *updateWatch) {
		w.Arrived()
		w.after(t, 24*time.Hour, 0, "a development build has no version to compare")
	})
}

// Catches a lost network hiding a release, or ending the checks.
func TestUpdatesKeepTheLastStateWhenACheckFails(t *testing.T) {
	t.Parallel()
	watchUpdates(t, "1.7.0", func(t *testing.T, w *updateWatch) {
		w.Arrived()
		w.after(t, time.Minute, 1, "the first client arrived")
		found := w.State()
		if found.Release.Version != "1.8.0" {
			t.Fatalf("state = %+v", found)
		}
		w.releases.say("")
		w.after(t, 6*time.Hour, 2, "six hours have passed")
		w.Arrived()
		w.after(t, time.Minute, 3, "an arrival retries a failed check")
		if got := w.State(); got != found {
			t.Fatalf("state after failures = %+v, want %+v", got, found)
		}
		w.releases.say(`{"tag_name":"v1.7.0"}`)
		w.after(t, 6*time.Hour, 4, "a failure does not end the checks")
		if got := w.State(); got != (UpdateState{Running: "1.7.0"}) {
			t.Fatalf("state after the release was withdrawn = %+v", got)
		}
	})
}

// Catches a window offered a release that is already on disk, or never offered it
// again once that build is taken away.
func TestUpdatesOfferOnlyWhatIsNewerThanTheBuildOnDisk(t *testing.T) {
	watchUpdates(t, "1.7.0", func(t *testing.T, w *updateWatch) {
		w.Arrived()
		w.after(t, time.Minute, 1, "the first client arrived")
		for _, step := range []struct{ installed, problem, offered string }{
			{"1.8.0", "", ""}, {"", "", "1.8.0"}, {"1.6.0", "", "1.8.0"}, {"1.8.0", "no room", ""},
		} {
			w.SetInstalled(step.installed, step.problem)
			if got := w.State(); got.Release.Version != step.offered || got.Installed != step.installed || got.Problem != step.problem {
				t.Fatalf("with %+v on disk the state is %+v", step, got)
			}
		}
		w.after(t, 6*time.Hour, 2, "six hours have passed")
		if got := w.State(); got.Release.Version != "" {
			t.Fatalf("a later check offered %+v", got.Release)
		}
	})
}
