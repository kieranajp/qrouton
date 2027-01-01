package core

import (
	"bytes"
	"context"
	"errors"
	"fmt"
	"log"
	"os"
	"reflect"
	"strings"
	"sync"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/github"
	"google.golang.org/protobuf/proto"
)

// fakeGitHub records which owners a refresh asked for and answers each with one
// repository, so the rules are exercised without a token or a network.
type fakeGitHub struct {
	mu             sync.Mutex
	all            []string
	one            []string
	cached         [][]github.Repo
	fails          map[string]error
	token          error
	tokenCalls     int
	branchesAnswer []string
	branchesErr    error
	branchCalls    []string
}

func newFakeGitHub() *fakeGitHub { return &fakeGitHub{fails: map[string]error{}} }

func (f *fakeGitHub) calls() gh {
	return gh{
		token: func(context.Context) (string, error) {
			f.mu.Lock()
			f.tokenCalls++
			f.mu.Unlock()
			return "t", f.token
		},
		branches: func(_ context.Context, _, owner, name string) ([]string, error) {
			f.mu.Lock()
			f.branchCalls = append(f.branchCalls, owner+"/"+name)
			f.mu.Unlock()
			if f.branchesErr != nil {
				return nil, f.branchesErr
			}
			return append([]string(nil), f.branchesAnswer...), nil
		},
		all: func(_ context.Context, _ string, orgs []string, _ []github.Repo) <-chan github.RefreshMsg {
			f.mu.Lock()
			f.all = append(f.all, orgs...)
			f.mu.Unlock()
			ch := make(chan github.RefreshMsg, 2*len(orgs)+1)
			var merged []github.Repo
			for _, owner := range orgs {
				ch <- github.RefreshMsg{Owner: owner, State: github.RefreshStarted}
				if err := f.fails[owner]; err != nil {
					ch <- github.RefreshMsg{Owner: owner, State: github.RefreshFailed, Err: err}
					continue
				}
				merged = append(merged, github.Repo{Org: owner, Name: "repo"})
				ch <- github.RefreshMsg{Owner: owner, State: github.RefreshSucceeded, Repos: merged}
			}
			ch <- github.RefreshMsg{State: github.RefreshComplete, Repos: merged}
			close(ch)
			return ch
		},
		one: func(_ context.Context, _, owner string) ([]github.Repo, error) {
			f.mu.Lock()
			f.one = append(f.one, owner)
			f.mu.Unlock()
			if err := f.fails[owner]; err != nil {
				return nil, err
			}
			return []github.Repo{{Org: owner, Name: "repo"}}, nil
		},
		cache: func(_ []string, repos []github.Repo) error {
			f.mu.Lock()
			f.cached = append(f.cached, repos)
			f.mu.Unlock()
			return nil
		},
	}
}

func (f *fakeGitHub) asked() ([]string, []string, int) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]string(nil), f.all...), append([]string(nil), f.one...), len(f.cached)
}

func (f *fakeGitHub) branchFetches() []string {
	f.mu.Lock()
	defer f.mu.Unlock()
	return append([]string(nil), f.branchCalls...)
}

func (f *fakeGitHub) tokenFetches() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return f.tokenCalls
}

// testRepositories is a repository list that never reads the user's own cache.
func testRepositories(t *testing.T, orgs []string, fake *fakeGitHub) (*Repositories, chan int, *[]RefreshEvent) {
	t.Helper()
	var mu sync.Mutex
	var events []RefreshEvent
	finished := make(chan int, 8)
	r := &Repositories{
		ctx: t.Context(),
		cfg: &config.Config{Orgs: orgs},
		events: emitFunc(func(event string, payload any) {
			if event != reposRefreshName {
				return
			}
			mu.Lock()
			events = append(events, payload.(RefreshEvent))
			mu.Unlock()
		}),
		gh:           fake.calls(),
		errs:         map[string]error{},
		done:         func(generation int) { finished <- generation },
		ownerTimeout: repoRefreshTimeout,
	}
	return r, finished, &events
}

func TestRefreshFetchesEveryOwnerAndStampsItsGenerationOnEveryEvent(t *testing.T) {
	t.Parallel()
	fake := newFakeGitHub()
	repos, finished, events := testRepositories(t, []string{"acme", "other"}, fake)

	gen := repos.Refresh()
	if gen != 1 {
		t.Fatalf("first refresh is generation %d", gen)
	}
	<-finished

	all, one, _ := fake.asked()
	if len(all) != 2 || len(one) != 0 {
		t.Fatalf("a clean refresh asked all=%v one=%v", all, one)
	}
	if len(*events) == 0 {
		t.Fatal("a refresh emitted nothing")
	}
	for _, event := range *events {
		if event.Generation != gen {
			t.Fatalf("event %+v does not carry generation %d", event, gen)
		}
	}
	if got := repos.Cached(); len(got) != 2 {
		t.Fatalf("the refreshed list is %+v", got)
	}
}

// One button serves refresh and retry both: with an owner still failing, only
// that owner is refetched.
func TestARefreshAfterAFailureRefetchesOnlyTheFailedOwner(t *testing.T) {
	t.Parallel()
	fake := newFakeGitHub()
	fake.fails["other"] = errors.New("unavailable")
	repos, finished, _ := testRepositories(t, []string{"acme", "other"}, fake)

	repos.Refresh()
	<-finished
	if repos.clean() {
		t.Fatal("a failed owner left no error behind")
	}

	fake.fails = map[string]error{}
	repos.Refresh()
	<-finished

	all, one, cached := fake.asked()
	if len(all) != 2 {
		t.Fatalf("the retry fanned out over every owner again: %v", all)
	}
	if len(one) != 1 || one[0] != "other" {
		t.Fatalf("the retry refetched %v, want the failed owner alone", one)
	}
	if cached != 1 {
		t.Fatalf("the cache was written %d times, want once — after every owner came back clean", cached)
	}
	if !repos.clean() {
		t.Fatal("a clean retry left the owner's error behind")
	}
}

func TestAStalledRetryFailsThatOwnerAloneAtItsDeadline(t *testing.T) {
	t.Parallel()
	fake := newFakeGitHub()
	fake.fails["slow"] = errors.New("unavailable")
	fake.fails["quick"] = errors.New("unavailable")
	repos, finished, events := testRepositories(t, []string{"slow", "quick"}, fake)
	repos.Refresh()
	<-finished

	repos.ownerTimeout = 20 * time.Millisecond
	answer := repos.gh.one
	repos.gh.one = func(ctx context.Context, token, owner string) ([]github.Repo, error) {
		if owner == "slow" {
			<-ctx.Done()
			return nil, ctx.Err()
		}
		return answer(ctx, token, owner)
	}
	fake.fails = map[string]error{}
	*events = nil
	retry := repos.Refresh()
	select {
	case <-finished:
	case <-time.After(5 * time.Second):
		t.Fatal("a stalled owner held the retry past its deadline")
	}

	outcome := map[string]RefreshEvent{}
	for _, event := range *events {
		if event.Generation == retry && event.Owner != "" && event.State != string(github.RefreshStarted) {
			outcome[event.Owner] = event
		}
	}
	if got := outcome["slow"]; got.State != string(github.RefreshFailed) || got.Error != context.DeadlineExceeded.Error() {
		t.Fatalf("the stalled owner ended %+v, want failed at its deadline", got)
	}
	if got := outcome["quick"]; got.State != string(github.RefreshSucceeded) {
		t.Fatalf("the other owner ended %+v, want succeeded", got)
	}
}

func TestARetryThatStillFailsWritesNoCache(t *testing.T) {
	t.Parallel()
	fake := newFakeGitHub()
	fake.fails["other"] = errors.New("unavailable")
	repos, finished, _ := testRepositories(t, []string{"acme", "other"}, fake)

	repos.Refresh()
	<-finished
	repos.Refresh()
	<-finished

	if _, _, cached := fake.asked(); cached != 0 {
		t.Fatalf("the cache was written %d times while an owner was still failing", cached)
	}
}

// Events broadcast process-wide, so a superseded refresh's events are still in
// flight. They are dropped rather than applied.
func TestASupersededRefreshsEventsAreDropped(t *testing.T) {
	t.Parallel()
	fake := newFakeGitHub()
	repos, _, events := testRepositories(t, []string{"acme"}, fake)
	repos.gen = 7

	if repos.push(6, github.RefreshMsg{Owner: "acme", State: github.RefreshSucceeded,
		Repos: []github.Repo{{Org: "stale", Name: "repo"}}}) {
		t.Fatal("a stale generation was applied")
	}
	if got := repos.Cached(); len(got) != 0 {
		t.Fatalf("a stale refresh replaced the list: %+v", got)
	}
	if len(*events) != 0 {
		t.Fatalf("a stale refresh reached the window: %+v", *events)
	}
	if !repos.push(7, github.RefreshMsg{Owner: "acme", State: github.RefreshSucceeded,
		Repos: []github.Repo{{Org: "acme", Name: "repo"}}}) {
		t.Fatal("the live generation was dropped")
	}
	if got := repos.Cached(); len(got) != 1 {
		t.Fatalf("the live refresh did not land: %+v", got)
	}
}

// A refresh in flight is abandoned rather than raced: the second one cancels the
// first's context, and the first's remaining events are dropped by generation.
func TestARefreshCancelsThePriorOne(t *testing.T) {
	t.Parallel()
	fake := newFakeGitHub()
	repos, _, _ := testRepositories(t, []string{"acme"}, fake)
	contexts := make(chan context.Context, 2)
	live := repos.gh
	repos.gh.all = func(ctx context.Context, _ string, _ []string, _ []github.Repo) <-chan github.RefreshMsg {
		contexts <- ctx
		return live.all(ctx, "t", []string{"acme"}, nil)
	}

	first := repos.Refresh()
	firstCtx := <-contexts
	second := repos.Refresh()
	<-contexts
	if second <= first {
		t.Fatalf("a second refresh reused generation %d", second)
	}
	select {
	case <-firstCtx.Done():
	case <-time.After(time.Second):
		t.Fatal("the superseded refresh's context is still live")
	}
}

// Catches a failure that only the window saw, and noise from a refresh that was replaced or stopped.
func TestEachOwnerThatFailsARefreshIsLoggedOnce(t *testing.T) {
	var logged bytes.Buffer
	log.SetOutput(&logged)
	t.Cleanup(func() { log.SetOutput(os.Stderr) })
	fake := newFakeGitHub()
	fake.fails = map[string]error{"acme": errors.New("502 from GitHub"), "other": errors.New("no such owner")}
	repos, finished, _ := testRepositories(t, []string{"acme", "other", "fine"}, fake)

	gen := repos.Refresh()
	<-finished
	for _, want := range []string{"acme could not be refreshed: 502 from GitHub", "other could not be refreshed: no such owner"} {
		if got := strings.Count(logged.String(), want); got != 1 {
			t.Fatalf("logged %q %d times:\n%s", want, got, logged.String())
		}
	}
	if got := strings.Count(logged.String(), "\n"); got != 2 {
		t.Fatalf("logged %d lines for two failures:\n%s", got, logged.String())
	}

	logged.Reset()
	repos.push(gen-1, github.RefreshMsg{Owner: "acme", State: github.RefreshFailed, Err: errors.New("late")})
	repos.push(gen, github.RefreshMsg{Owner: "acme", State: github.RefreshFailed, Err: fmt.Errorf("github: %w", context.Canceled)})
	if logged.Len() != 0 {
		t.Fatalf("logged a refresh that was replaced or stopped:\n%s", logged.String())
	}
}

func TestATokenFailureFailsEveryOwnerAndCompletes(t *testing.T) {
	t.Parallel()
	fake := newFakeGitHub()
	fake.token = errors.New("no token")
	repos, finished, events := testRepositories(t, []string{"acme", "other"}, fake)

	repos.Refresh()
	<-finished

	failed := map[string]bool{}
	complete := false
	for _, event := range *events {
		switch event.State {
		case string(github.RefreshFailed):
			failed[event.Owner] = true
			if event.Error != "no token" {
				t.Fatalf("failure event carries %q, not the error's text", event.Error)
			}
		case string(github.RefreshComplete):
			complete = true
		}
	}
	if len(failed) != 2 || !complete {
		t.Fatalf("a token failure reported failed=%v complete=%v", failed, complete)
	}
}

// Catches a token failure that completes with no list, which the window reads as
// an empty one and clears the repositories on screen.
func TestATokenFailureCompletesWithTheListAlreadyShown(t *testing.T) {
	t.Parallel()
	fake := newFakeGitHub()
	fake.token = errors.New("no token")
	repos, finished, events := testRepositories(t, []string{"acme"}, fake)
	repos.repos = []github.Repo{{Org: "acme", Name: "api"}}

	repos.Refresh()
	<-finished

	for _, event := range *events {
		if event.State == string(github.RefreshComplete) && (len(event.Repos) != 1 || event.Repos[0].Name != "api") {
			t.Fatalf("the complete event carried %v, want the list already shown", event.Repos)
		}
	}
}

func TestARetryDropsReposOfAnOwnerThatLeftTheConfiguration(t *testing.T) {
	t.Parallel()
	fake := newFakeGitHub()
	fake.fails["acme"] = errors.New("unavailable")
	repos, finished, _ := testRepositories(t, []string{"acme"}, fake)

	repos.Refresh()
	<-finished
	repos.mu.Lock()
	repos.repos = append(repos.repos, github.Repo{Org: "gone", Name: "orphan"})
	repos.mu.Unlock()

	fake.fails = map[string]error{}
	repos.Refresh()
	<-finished

	for _, repo := range repos.Cached() {
		if repo.Org == "gone" {
			t.Fatalf("the list kept %s, whose owner is no longer configured", repo.ID())
		}
	}
}

func TestBranchesPutsTheDefaultFirstAndDropsItFromTheRest(t *testing.T) {
	t.Parallel()
	fake := newFakeGitHub()
	fake.branchesAnswer = []string{"feature-a", "main"}
	repos, _, _ := testRepositories(t, nil, fake)
	repos.mu.Lock()
	repos.repos = []github.Repo{{Org: "acme", Name: "api", DefaultBranch: "main"}}
	repos.mu.Unlock()

	got := repos.Branches(t.Context(), "acme/api")
	if got.DefaultBranch != "main" || got.Error != "" {
		t.Fatalf("Branches = %+v", got)
	}
	if want := []string{"main", "feature-a"}; !reflect.DeepEqual(got.Branches, want) {
		t.Fatalf("branches = %v, want %v", got.Branches, want)
	}
}

func TestBranchesMemoisesASuccessfulFetch(t *testing.T) {
	t.Parallel()
	fake := newFakeGitHub()
	fake.branchesAnswer = []string{"main"}
	repos, _, _ := testRepositories(t, nil, fake)
	repos.mu.Lock()
	repos.repos = []github.Repo{{Org: "acme", Name: "api", DefaultBranch: "main"}}
	repos.mu.Unlock()

	first := repos.Branches(t.Context(), "acme/api")
	second := repos.Branches(t.Context(), "acme/api")
	if !proto.Equal(first, second) {
		t.Fatalf("Branches = %+v, then %+v", first, second)
	}
	if got := fake.branchFetches(); len(got) != 1 {
		t.Fatalf("branches fetched %v, want exactly one fetch", got)
	}
}

func TestBranchesFailureIsNotMemoisedAndRetries(t *testing.T) {
	t.Parallel()
	fake := newFakeGitHub()
	fake.branchesErr = errors.New("unavailable")
	repos, _, _ := testRepositories(t, nil, fake)
	repos.mu.Lock()
	repos.repos = []github.Repo{{Org: "acme", Name: "api", DefaultBranch: "main"}}
	repos.mu.Unlock()

	got := repos.Branches(t.Context(), "acme/api")
	if got.DefaultBranch != "main" || got.Error == "" {
		t.Fatalf("Branches = %+v, want the default branch alone and a non-empty error", got)
	}
	if want := []string{"main"}; !reflect.DeepEqual(got.Branches, want) {
		t.Fatalf("branches = %v, want %v", got.Branches, want)
	}

	repos.Branches(t.Context(), "acme/api")
	if got := fake.branchFetches(); len(got) != 2 {
		t.Fatalf("branches fetched %v, want a retry on the next call", got)
	}
}

func TestBranchesOfAnUnknownIDIsNotFetched(t *testing.T) {
	t.Parallel()
	fake := newFakeGitHub()
	repos, _, _ := testRepositories(t, nil, fake)

	got := repos.Branches(t.Context(), "acme/api")
	if !proto.Equal(got, &qroutonv1.BranchList{}) {
		t.Fatalf("Branches = %+v, want a zero value for an unknown id", got)
	}
	if got := fake.branchFetches(); len(got) != 0 {
		t.Fatalf("branches fetched %v, want none for an unknown id", got)
	}
	if got := fake.tokenFetches(); got != 0 {
		t.Fatalf("token fetched %d times, want none for an unknown id", got)
	}
}
