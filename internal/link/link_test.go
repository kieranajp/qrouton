package link

import (
	"context"
	"errors"
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

const wait = 20 * time.Second

func eventually(t *testing.T, what string, condition func() bool) {
	t.Helper()
	for deadline := time.Now().Add(wait); !condition(); time.Sleep(10 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatalf("timed out waiting for %s", what)
		}
	}
}

// host is a machine behind a fake ssh, with a daemon that only says Hello.
type host struct {
	dir    string
	daemon *grpc.Server
	served chan error
	stop   context.CancelFunc
}

type daemon struct {
	qroutonv1.UnimplementedWorkbenchServiceServer
	build   string
	refuses bool
}

func (d daemon) Hello(context.Context, *qroutonv1.HelloRequest) (*qroutonv1.HelloResponse, error) {
	if d.refuses {
		return nil, status.Error(codes.FailedPrecondition, "another protocol")
	}
	return &qroutonv1.HelloResponse{Build: d.build}, nil
}

func newHost(t *testing.T) *host {
	t.Helper()
	dir, err := os.MkdirTemp("/tmp", "qrl-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	h := &host{dir: dir}
	bin, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	script := fmt.Sprintf("#!/bin/sh\nexec env %s=%q %q \"$@\"\n", fakeSSHEnvVar, dir, bin)
	if err := os.WriteFile(filepath.Join(dir, "ssh"), []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", dir+":"+os.Getenv("PATH"))
	h.serves(t, daemon{build: "far-build"})
	return h
}

func (h *host) serves(t *testing.T, d daemon) {
	t.Helper()
	if h.daemon != nil {
		h.daemon.Stop()
	}
	listener, err := net.Listen("unix", filepath.Join(h.dir, "daemon"))
	if err != nil {
		t.Fatal(err)
	}
	h.daemon = grpc.NewServer()
	qroutonv1.RegisterWorkbenchServiceServer(h.daemon, d)
	server := h.daemon
	go func() { _ = server.Serve(listener) }()
	t.Cleanup(server.Stop)
}

// does sets how the next sign-in or relay behaves. An empty one works.
func (h *host) does(t *testing.T, role, what string) {
	t.Helper()
	next := filepath.Join(h.dir, "next")
	if err := errors.Join(os.WriteFile(next, []byte(what), 0o600), os.Rename(next, filepath.Join(h.dir, role))); err != nil {
		t.Fatal(err)
	}
}

func (h *host) runs(role string) (pids []int) {
	body, _ := os.ReadFile(filepath.Join(h.dir, role+".pids"))
	for _, field := range strings.Fields(string(body)) {
		pid, _ := strconv.Atoi(field)
		pids = append(pids, pid)
	}
	return pids
}

// drop kills the newest ssh, as a dead network ends one.
func (h *host) drop(t *testing.T) {
	t.Helper()
	runs := h.runs("signin")
	if err := syscall.Kill(runs[len(runs)-1], syscall.SIGKILL); err != nil {
		t.Fatal(err)
	}
}

func (h *host) files(t *testing.T) workbench.LinkFiles {
	t.Helper()
	files, err := workbench.NewLinkFiles(Format, "forge")
	if err != nil {
		t.Fatal(err)
	}
	return files
}

// start serves a link in this process.
func (h *host) start(t *testing.T) Starter {
	return func(_ context.Context, files workbench.LinkFiles) error {
		ctx, stop := context.WithCancel(context.Background())
		served := make(chan error, 1)
		h.served, h.stop = served, stop
		go func() { served <- Serve(ctx, "forge", "near-build") }()
		t.Cleanup(func() {
			stop()
			select {
			case err := <-served:
				if err != nil {
					t.Error(err)
				}
				served <- nil
			case <-time.After(wait):
				t.Error("the link never ended")
			}
			for _, pid := range append(h.runs("signin"), h.runs("relay")...) {
				if !errors.Is(syscall.Kill(pid, 0), syscall.ESRCH) {
					t.Errorf("ssh %d outlived the link", pid)
				}
			}
			if left, _ := filepath.Glob(strings.TrimSuffix(files.Data, ".grpc") + "*"); len(left) != 0 {
				t.Errorf("the link left %q", left)
			}
		})
		eventually(t, "the link to listen", func() bool { return workbench.Answered(files.Status) })
		return nil
	}
}

func (h *host) join(t *testing.T) *Holder {
	t.Helper()
	holder, err := Join(t.Context(), "forge", h.start(t))
	if err != nil {
		t.Fatal(err)
	}
	return holder
}

func send(t *testing.T, h *Holder, r Request) {
	t.Helper()
	if err := h.Send(r); err != nil {
		t.Fatal(err)
	}
}

func until(t *testing.T, h *Holder, what string, wanted func(Event) bool) Event {
	t.Helper()
	for limit := time.After(wait); ; {
		select {
		case e, ok := <-h.Events():
			if !ok {
				t.Fatalf("the link went before %s", what)
			}
			if wanted(e) {
				return e
			}
		case <-limit:
			t.Fatalf("timed out waiting for %s", what)
		}
	}
}

func is(state State) func(Event) bool { return func(e Event) bool { return e.State == state } }

func tried(e Event) bool { return e.Tried }

// connected is a holder whose attempt has worked.
func (h *host) connected(t *testing.T) *Holder {
	t.Helper()
	holder := h.join(t)
	send(t, holder, Request{Verb: Try})
	if e := until(t, holder, "the connection", tried); e.State != Up || e.Build != "far-build" {
		t.Fatalf("the first attempt ended as %+v", e)
	}
	return holder
}

// Catches an opening attempt that is retried unasked, or that gives the wrong
// reason, which picks the headline and the exit code.
func TestAFirstAttemptThatFailsStops(t *testing.T) {
	for _, tc := range []struct {
		role, does string
		reason     Reason
		own        bool
	}{
		{"signin", "refuses", Refused, false},
		{"signin", "distrusts", HostKey, false},
		{"signin", "unreachable", Unreachable, false},
		{"relay", "no daemon", NoDaemon, true},
		{"relay", "no qrouton", NotFound, true},
		{"relay", "old qrouton", Version, true},
		{"relay", "full", "", false},
	} {
		t.Run(tc.does, func(t *testing.T) {
			shortFirstRetry(t, 100*time.Millisecond)
			h := newHost(t)
			h.does(t, tc.role, tc.does)
			holder := h.join(t)
			defer holder.Close()
			send(t, holder, Request{Verb: Try})
			until(t, holder, "the attempt", is(Connecting))
			if e := until(t, holder, "its end", tried); e.State != Stopped || e.Reason != tc.reason || e.Own != tc.own || e.Text == "" {
				t.Fatalf("ended as %+v", e)
			}
			if tc.does == "unreachable" {
				time.Sleep(firstRetry * 3 / 2)
			}
			if runs := h.runs("signin"); len(runs) != 1 {
				t.Fatalf("ssh signed in %d times", len(runs))
			}
		})
	}
}

// Catches a lost link that is not mended, a retry that asks, a refused retry that is repeated until
// the host blocks the address, and a stopped link that cannot be tried again.
func TestALostLinkIsRetriedUntilItIsRefused(t *testing.T) {
	shortFirstRetry(t, 100*time.Millisecond)
	h := newHost(t)
	holder := h.connected(t)
	defer holder.Close()
	h.does(t, "signin", "unreachable")
	h.drop(t)
	if e := until(t, holder, "the loss", is(Retrying)); e.Reason != Lost {
		t.Fatalf("a killed ssh is %+v", e)
	}
	until(t, holder, "a failed retry", func(e Event) bool { return e.State == Retrying && e.Reason == Unreachable })
	h.does(t, "signin", "")
	until(t, holder, "the link to come back", is(Up))

	h.does(t, "signin", "asks")
	h.drop(t)
	if e := until(t, holder, "the refusal", func(e Event) bool { return e.State == Stopped || e.Kind == KindQuestion }); e.Reason != Refused || e.Tried {
		t.Fatalf("a refused retry is %+v", e)
	}
	before := len(h.runs("signin"))
	time.Sleep(firstRetry * 5 / 2)
	if after := len(h.runs("signin")); after != before {
		t.Fatalf("a refused sign-in was repeated %d times", after-before)
	}
	h.does(t, "signin", "")
	send(t, holder, Request{Verb: Try})
	until(t, holder, "a new attempt", is(Connecting))
	until(t, holder, "the link to work again", is(Up))
}

// Catches a daemon's restart that costs a sign-in, a client left waiting on a
// link that is down, and a daemon of another protocol retried for ever.
func TestAMissingDaemonIsAwaitedOverTheSameSignIn(t *testing.T) {
	shortFirstRetry(t, 100*time.Millisecond)
	h := newHost(t)
	holder := h.connected(t)
	defer holder.Close()
	h.does(t, "relay", "no daemon")
	client := func() {
		t.Helper()
		conn, err := net.Dial("unix", h.files(t).Data)
		if err != nil {
			t.Fatal(err)
		}
		defer conn.Close()
		_ = conn.SetReadDeadline(time.Now().Add(wait))
		if n, err := conn.Read(make([]byte, 1)); n != 0 || !errors.Is(err, io.EOF) {
			t.Fatalf("a client of a link that is down read %d bytes, %v", n, err)
		}
	}
	client()
	if e := until(t, holder, "the daemon to be missed", is(Retrying)); e.Reason != NoDaemon || !e.Own {
		t.Fatalf("a missing daemon is %+v", e)
	}
	client()
	h.does(t, "relay", "")
	until(t, holder, "the daemon's return", is(Up))
	if runs := h.runs("signin"); len(runs) != 1 {
		t.Fatalf("ssh signed in %d times", len(runs))
	}

	h.serves(t, daemon{refuses: true})
	h.drop(t)
	if e := until(t, holder, "the refusal", is(Stopped)); e.Reason != Version || e.Text != "another protocol" {
		t.Fatalf("another protocol is %+v", e)
	}
}

// Catches one client too many, which sshd refuses, taking the others down.
func TestARefusedClientLeavesTheLinkUp(t *testing.T) {
	h := newHost(t)
	holder := h.connected(t)
	defer holder.Close()
	h.does(t, "relay", "full")
	conn, err := net.Dial("unix", h.files(t).Data)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	if e := until(t, holder, "ssh's words", func(e Event) bool { return e.Kind != KindState || e.State != Up }); !strings.Contains(string(e.Output), "refused by peer") {
		t.Fatalf("got %+v", e)
	}
	_, _ = conn.Read(make([]byte, 1))
	send(t, holder, Request{Verb: Try})
	if e := until(t, holder, "a refused check", tried); e.State != Stopped || !strings.Contains(e.Text, "refused by peer") {
		t.Fatalf("a check that was refused says %+v", e)
	}
	other := h.join(t)
	defer other.Close()
	if e := until(t, other, "the state", func(Event) bool { return true }); e.State != Up {
		t.Fatalf("the link is %+v", e)
	}
}

// Catches a check of a link that is up reporting a version since replaced.
func TestTryingAnUpLinkAsksTheDaemonAgain(t *testing.T) {
	h := newHost(t)
	holder := h.connected(t)
	defer holder.Close()
	h.serves(t, daemon{build: "next-build"})
	send(t, holder, Request{Verb: Try})
	if e := until(t, holder, "the answer", tried); e.State != Up || e.Build != "next-build" || len(h.runs("signin")) != 1 {
		t.Fatalf("got %+v after %d sign-ins", e, len(h.runs("signin")))
	}
}

// Catches a Try now that waits behind an attempt that can ask nobody, and a
// failure that ends the retries of others.
func TestTryNowReplacesAnAutomaticAttempt(t *testing.T) {
	shortFirstRetry(t, 100*time.Millisecond)
	h := newHost(t)
	holder := h.connected(t)
	defer holder.Close()
	h.does(t, "signin", "hangs")
	h.drop(t)
	eventually(t, "the automatic attempt", func() bool { return len(h.runs("signin")) == 2 })
	h.does(t, "signin", "unreachable")
	send(t, holder, Request{Verb: Try})
	if e := until(t, holder, "its end", tried); e.State != Retrying || e.Reason != Unreachable {
		t.Fatalf("a failed Try now ended as %+v", e)
	}
	h.does(t, "signin", "asks")
	send(t, holder, Request{Verb: Try, Ask: true})
	q := until(t, holder, "the question", func(e Event) bool { return e.Kind == KindQuestion })
	if q.Question != "me@forge's password: " {
		t.Fatalf("asked %q", q.Question)
	}
	send(t, holder, Request{Verb: Answer, ID: q.ID + 1, Text: "wrong"})
	send(t, holder, Request{Verb: Answer, ID: q.ID, Text: "sesame"})
	until(t, holder, "the connection", is(Up))
}

// oneOutcome gives the end of this holder's own attempt, and fails on a second.
func oneOutcome(t *testing.T, h *Holder) Event {
	t.Helper()
	first := until(t, h, "its outcome", tried)
	for quiet := time.After(500 * time.Millisecond); ; {
		select {
		case e, ok := <-h.Events():
			if !ok || e.Tried {
				t.Fatalf("after %+v came %+v", first, e)
			}
		case <-quiet:
			return first
		}
	}
}

// Catches a script's attempt that nobody can answer stopping a link that a
// person was there to save, and a script left without its one outcome.
func TestATryThatMayAskTakesOverFromOneThatMayNot(t *testing.T) {
	h := newHost(t)
	holder := h.connected(t)
	defer holder.Close()
	h.does(t, "signin", "hangs")
	h.drop(t)
	eventually(t, "the automatic attempt", func() bool { return len(h.runs("signin")) == 2 })
	script, queued, person := h.join(t), h.join(t), h.join(t)
	defer script.Close()
	defer queued.Close()
	defer person.Close()
	send(t, script, Request{Verb: Try})
	eventually(t, "the script's attempt", func() bool { return len(h.runs("signin")) == 3 })
	send(t, queued, Request{Verb: Try})
	h.does(t, "signin", "asks")
	send(t, person, Request{Verb: Try, Ask: true})
	q := until(t, person, "the question", func(e Event) bool { return e.Kind == KindQuestion || e.Tried })
	if q.Tried {
		t.Fatalf("the person was told %+v before any question", q)
	}
	send(t, person, Request{Verb: Answer, ID: q.ID, Text: "sesame"})
	for name, h := range map[string]*Holder{"person": person, "script": script, "queued": queued} {
		if e := oneOutcome(t, h); e.State != Up {
			t.Errorf("the %s was told %+v", name, e)
		}
	}
	if e := until(t, holder, "the end of it", func(e Event) bool { return e.State == Up || e.State == Stopped }); e.State != Up {
		t.Errorf("the other holder was told %+v", e)
	}
}

// Catches a script that never hears back because the person who took over left.
func TestATakenOverTryRunsWhenThePersonCancels(t *testing.T) {
	h := newHost(t)
	h.does(t, "signin", "hangs")
	script, person := h.join(t), h.join(t)
	defer script.Close()
	defer person.Close()
	send(t, script, Request{Verb: Try})
	eventually(t, "the script's attempt", func() bool { return len(h.runs("signin")) == 1 })
	h.does(t, "signin", "asks")
	send(t, person, Request{Verb: Try, Ask: true})
	until(t, person, "the question", func(e Event) bool { return e.Kind == KindQuestion })
	h.does(t, "signin", "")
	send(t, person, Request{Verb: Cancel})
	if e := oneOutcome(t, person); e.State != Stopped || e.Reason != "" {
		t.Errorf("the person's cancelled try ended as %+v", e)
	}
	if e := oneOutcome(t, script); e.State != Up {
		t.Errorf("the script was told %+v", e)
	}
}

// lossy is a link that has lost its host, on which nothing starts by itself.
func lossy(running *try) *server {
	s := &server{
		wasUp: true, delay: firstRetry, retry: time.NewTimer(time.Hour), do: make(chan func()), over: make(chan struct{}),
		state: Event{Kind: KindState, State: Retrying, Reason: Lost},
	}
	s.running = &attempt{try: running, cancel: func() {}}
	return s
}

func (s *server) queued() (members []*member) {
	for _, t := range s.waiting {
		members = append(members, t.member)
	}
	return members
}

// Catches a refusal that crosses with a person's Try now, and stops the link for
// every holder just before the person is asked.
func TestARefusalThatWasTakenOverDoesNotCount(t *testing.T) {
	script, person, other := &member{}, &member{}, &member{}
	s := lossy(&try{member: script})
	s.wantAttempt(&try{member: person, ask: true})
	s.wantAttempt(&try{member: other, ask: true})
	if got := s.queued(); !slices.Equal(got, []*member{person, other, script}) {
		t.Fatalf("the queue is %v", got)
	}
	// So that nothing in the queue starts.
	s.leaving = true
	s.finish(s.running, nil, "", &failure{reason: Refused}, false)
	if s.state.State != Retrying || !s.wasUp {
		t.Fatalf("the link is %+v", s.state)
	}
}

// Catches a try that its holder gave up, by leaving or asking again, made for it
// all the same, when its refusal could stop the link for everybody else.
func TestATakeoverDoesNotReviveATryThatWasGivenUp(t *testing.T) {
	script, person := &member{}, &member{}
	s := lossy(&try{member: script})
	s.withdraw(script)
	s.wantAttempt(&try{member: person, ask: true})
	if got := s.queued(); !slices.Equal(got, []*member{person}) {
		t.Fatalf("after a cancel the queue is %v", got)
	}
	s = lossy(&try{member: script})
	s.wantAttempt(&try{member: script})
	s.wantAttempt(&try{member: person, ask: true})
	if got := s.queued(); !slices.Equal(got, []*member{person, script}) {
		t.Fatalf("after a second try the queue is %v", got)
	}
}

// Catches a holder given the outcome of an attempt that somebody else made.
func TestEachHolderGetsItsOwnAttempt(t *testing.T) {
	h := newHost(t)
	h.does(t, "signin", "asks")
	person, script := h.join(t), h.join(t)
	defer person.Close()
	defer script.Close()
	send(t, person, Request{Verb: Try, Ask: true})
	q := until(t, person, "the question", func(e Event) bool { return e.Kind == KindQuestion })
	send(t, script, Request{Verb: Try})
	send(t, person, Request{Verb: Answer, ID: q.ID, Text: "wrong"})
	if e := until(t, person, "the refusal", tried); e.Reason != Refused {
		t.Fatalf("a wrong password is %+v", e)
	}
	if e := until(t, script, "its own attempt", tried); e.Reason != Refused {
		t.Fatalf("the second attempt ended as %+v", e)
	}
	if runs := h.runs("signin"); len(runs) != 2 {
		t.Fatalf("two holders made %d attempts", len(runs))
	}
}

// Catches a window left waiting because it cancelled in the queue, or told that
// its new attempt had failed when only the one it replaced had.
func TestEveryTryHasOneOutcome(t *testing.T) {
	h := newHost(t)
	h.does(t, "signin", "asks")
	person, other := h.join(t), h.join(t)
	defer person.Close()
	defer other.Close()
	question := func(e Event) bool { return e.Kind == KindQuestion }
	send(t, person, Request{Verb: Try, Ask: true})
	first := until(t, person, "the question", question)
	send(t, other, Request{Verb: Try})
	send(t, other, Request{Verb: Cancel})
	if e := until(t, other, "the end of the wait", tried); e.State != Stopped || e.Reason != "" {
		t.Fatalf("a cancelled wait ends as %+v", e)
	}
	send(t, person, Request{Verb: Try, Ask: true})
	if e := until(t, person, "the next question", func(e Event) bool { return e.Tried || question(e) }); e.Tried || e.ID == first.ID {
		t.Fatalf("a replaced attempt is %+v", e)
	}
	send(t, person, Request{Verb: Try, Ask: true})
	send(t, person, Request{Verb: Cancel})
	until(t, person, "the one outcome", tried)
	// The replaced attempt ends in this time, and would add its own.
	time.Sleep(500 * time.Millisecond)
	send(t, person, Request{Verb: Try, Ask: true})
	if e := until(t, person, "the last question", func(e Event) bool { return e.Tried || question(e) }); e.Tried {
		t.Fatalf("a cancelled attempt had a second outcome, %+v", e)
	}
}

// Catches a host that can never be reached again, because the ssh of a killed
// link has hung.
func TestAHungSignInOfAKilledLinkDoesNotBlockTheHost(t *testing.T) {
	h := newHost(t)
	files := h.files(t)
	hung, err := net.Listen("unix", files.Control)
	if err != nil {
		t.Fatal(err)
	}
	defer hung.Close()
	h.does(t, "exit", "hangs")
	h.connected(t).Close()
}

// Catches a link nobody joined, because its starter died, living for ever.
func TestALinkThatNobodyJoinsEnds(t *testing.T) {
	previous := joinWait
	joinWait = 100 * time.Millisecond
	t.Cleanup(func() { joinWait = previous })
	h := newHost(t)
	served := make(chan error, 1)
	go func() { served <- Serve(t.Context(), "forge", "") }()
	select {
	case err := <-served:
		if err != nil {
			t.Fatal(err)
		}
	case <-time.After(wait):
		t.Fatal("the link waited for ever")
	}
	if _, err := os.Lstat(h.files(t).Data); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("it left its socket: %v", err)
	}
}

// Catches a logout that leaves ssh behind, and a holder that never learns of it.
func TestALinkToldToEndTakesEverythingWithIt(t *testing.T) {
	h := newHost(t)
	holder := h.connected(t)
	defer holder.Close()
	h.stop()
	for limit := time.After(wait); ; {
		select {
		case _, ok := <-holder.Events():
			if !ok {
				return
			}
		case <-limit:
			t.Fatal("the holder was not told")
		}
	}
}

// Catches files of a killed link that stop another from ever starting.
func TestAKilledLinksFilesAreReplaced(t *testing.T) {
	h := newHost(t)
	files := h.files(t)
	for _, path := range []string{files.Data, files.Status, files.Control} {
		left, err := net.ListenUnix("unix", &net.UnixAddr{Name: path, Net: "unix"})
		if err != nil {
			t.Fatal(err)
		}
		left.SetUnlinkOnClose(false)
		_ = left.Close()
	}
	h.connected(t).Close()
}

// Catches a link that outlives its last holder, until some later limit.
func TestALinkEndsWithItsLastHolder(t *testing.T) {
	h := newHost(t)
	first, last := h.connected(t), h.join(t)
	first.Close()
	if e := until(t, last, "the state", is(Up)); e.Socket == "" {
		t.Fatalf("got %+v", e)
	}
	last.Close()
	select {
	case err := <-h.served:
		h.served <- err
	case <-time.After(joinWait / 2):
		t.Fatal("the link is still there")
	}
}

// Catches a holder that joins a link as it ends, and is cut off.
func TestALinkStaysForAHolderThatJoinsAsItEnds(t *testing.T) {
	h := newHost(t)
	first := h.connected(t)
	files := h.files(t)
	var next *Holder
	if err := files.WithLock(t.Context(), func() error {
		first.Close()
		// Long enough for the link to see that nobody is left, and want the lock.
		time.Sleep(300 * time.Millisecond)
		var err error
		next, err = join(t.Context(), files)
		return err
	}); err != nil {
		t.Fatal(err)
	}
	defer next.Close()
	time.Sleep(300 * time.Millisecond)
	send(t, next, Request{Verb: Try})
	if e := until(t, next, "an answer", tried); e.State != Up {
		t.Fatalf("the link is %+v", e)
	}
}

// Catches a sign-in that a killed link left behind, which would stay open for
// as long as the host does.
func TestALinkEndsTheSignInOfAKilledOne(t *testing.T) {
	h := newHost(t)
	files := h.files(t)
	orphan := exec.Command("ssh", "-N", "-S", files.Control)
	if err := orphan.Start(); err != nil {
		t.Fatal(err)
	}
	ended := make(chan struct{})
	go func() { _ = orphan.Wait(); close(ended) }()
	t.Cleanup(func() { _ = orphan.Process.Kill() })
	eventually(t, "the orphan to share", func() bool { return workbench.Answered(files.Control) })
	h.join(t).Close()
	select {
	case <-ended:
	case <-time.After(wait):
		t.Fatal("it is still signed in")
	}
}

// Catches a Try now that spends its one chance to ask on a sign-in that died
// unnoticed, as one does while a laptop sleeps.
func TestTryNowSignsInAgainWhenTheOldSignInHasDied(t *testing.T) {
	h := newHost(t)
	holder := h.connected(t)
	defer holder.Close()
	h.does(t, "signin", "asks")
	h.does(t, "relay", "freezes")
	relays := len(h.runs("relay"))
	send(t, holder, Request{Verb: Try, Ask: true})
	eventually(t, "the attempt", func() bool { return len(h.runs("relay")) > relays })
	h.does(t, "relay", "")
	h.drop(t)
	q := until(t, holder, "the question", func(e Event) bool { return e.Kind == KindQuestion })
	send(t, holder, Request{Verb: Answer, ID: q.ID, Text: "sesame"})
	if e := until(t, holder, "the outcome", tried); e.State != Up {
		t.Fatalf("the try ended as %+v", e)
	}
}

// Catches a script that hangs behind a prompt somebody has walked away from.
func TestAHolderDoesNotWaitForSomebodyElsesAnswerForEver(t *testing.T) {
	previous := quietLimit
	quietLimit = time.Second
	t.Cleanup(func() { quietLimit = previous })
	h := newHost(t)
	h.does(t, "signin", "asks")
	person, script := h.join(t), h.join(t)
	defer person.Close()
	defer script.Close()
	send(t, person, Request{Verb: Try, Ask: true})
	q := until(t, person, "the question", func(e Event) bool { return e.Kind == KindQuestion })
	send(t, script, Request{Verb: Try})
	if e := until(t, script, "an end to the wait", tried); e.State != Stopped || !e.Own || !strings.Contains(e.Text, "waiting for an answer") {
		t.Fatalf("the wait ended as %+v", e)
	}
	send(t, person, Request{Verb: Answer, ID: q.ID, Text: "sesame"})
	until(t, person, "the connection", is(Up))
}

func shortFirstRetry(t *testing.T, d time.Duration) {
	t.Helper()
	previous := firstRetry
	firstRetry = d
	t.Cleanup(func() { firstRetry = previous })
}

func shortAskingLimit(t *testing.T, limit time.Duration) {
	t.Helper()
	previous := askingLimit
	askingLimit = limit
	t.Cleanup(func() { askingLimit = previous })
}

// Catches an ssh that stalls before it asks anything, and so keeps everybody
// from the host for ever.
func TestASilentSignInThatMayAskEnds(t *testing.T) {
	shortAskingLimit(t, 800*time.Millisecond)
	h := newHost(t)
	h.does(t, "signin", "hangs")
	person, script := h.join(t), h.join(t)
	defer person.Close()
	defer script.Close()
	send(t, person, Request{Verb: Try, Ask: true})
	eventually(t, "the stalled sign-in", func() bool { return len(h.runs("signin")) == 1 })
	h.does(t, "signin", "")
	send(t, script, Request{Verb: Try})
	if e := until(t, person, "an end to the stall", tried); e.State != Stopped || e.Reason != Unreachable || !e.Own || !strings.Contains(e.Text, "longer than 800ms") {
		t.Fatalf("the stall ended as %+v", e)
	}
	if e := until(t, script, "its own attempt", tried); e.State != Up {
		t.Fatalf("the holder behind it was told %+v", e)
	}
}

// Catches a prompt taken away from somebody who is slow to answer it.
func TestAQuestionOutlastsTheLimitOnSilence(t *testing.T) {
	shortAskingLimit(t, 600*time.Millisecond)
	h := newHost(t)
	h.does(t, "signin", "asks")
	person := h.join(t)
	defer person.Close()
	send(t, person, Request{Verb: Try, Ask: true})
	q := until(t, person, "the question", func(e Event) bool { return e.Kind == KindQuestion })
	time.Sleep(askingLimit * 3 / 2)
	send(t, person, Request{Verb: Answer, ID: q.ID, Text: "sesame"})
	if e := until(t, person, "the outcome", func(e Event) bool { return e.Tried || e.Kind == KindWithdrawn }); e.State != Up {
		t.Fatalf("a slow answer ended as %+v", e)
	}
}

// Catches a limit that an answer ends for good, or that gives ssh only what was
// left of it.
func TestTheLimitOnSilenceRestartsAfterAnAnswer(t *testing.T) {
	shortAskingLimit(t, 1200*time.Millisecond)
	h := newHost(t)
	h.does(t, "signin", "asks, then hangs")
	person := h.join(t)
	defer person.Close()
	send(t, person, Request{Verb: Try, Ask: true})
	q := until(t, person, "the question", func(e Event) bool { return e.Kind == KindQuestion })
	answered := time.Now()
	send(t, person, Request{Verb: Answer, ID: q.ID, Text: "sesame"})
	if e := until(t, person, "an end to the stall", tried); e.State != Stopped || e.Reason != Unreachable {
		t.Fatalf("the stall ended as %+v", e)
	}
	if took := time.Since(answered); took < askingLimit {
		t.Fatalf("ssh had only %v after the answer", took)
	}
}

// printed is what a follower prints, a line at a time.
type printed chan string

func (p printed) Write(line []byte) (int, error) {
	p <- string(line)
	return len(line), nil
}

// Catches a socket given to a script when nothing is behind it, because the
// link has not yet noticed that its daemon stopped.
func TestAFollowerThatJoinsFindsAStoppedDaemon(t *testing.T) {
	shortFirstRetry(t, 100*time.Millisecond)
	h := newHost(t)
	holder := h.connected(t)
	defer holder.Close()
	h.daemon.Stop()
	joiner := h.join(t)
	defer joiner.Close()
	var out, said strings.Builder
	var stopped *StoppedError
	ctx, cancel := context.WithTimeout(t.Context(), wait)
	defer cancel()
	if err := (Follower{Host: "forge", Out: &out, Err: &said}).Follow(ctx, joiner); !errors.As(err, &stopped) || stopped.Reason != NoDaemon {
		t.Fatalf("it ended with %v", err)
	}
	if out.String() != "" || strings.Contains(said.String(), "Connected") {
		t.Fatalf("it printed %q and %q", out.String(), said.String())
	}
	if e := until(t, holder, "the news", is(Retrying)); e.Reason != NoDaemon {
		t.Fatalf("the other holder was told %+v", e)
	}
	h.serves(t, daemon{build: "next-build"})
	until(t, holder, "the daemon's return", is(Up))
	if runs := h.runs("signin"); len(runs) != 1 {
		t.Fatalf("ssh signed in %d times", len(runs))
	}
}

// Catches followers that wait on each other for ever, announce each other's
// attempts too, or disturb a holder of a link that works.
func TestFollowersThatJoinTogetherEachAnnounceOnce(t *testing.T) {
	h := newHost(t)
	holder := h.connected(t)
	defer holder.Close()
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	const followers = 5
	out, said, ended := make(printed, 100), make(printed, 100), make(chan error, followers)
	for range followers {
		joiner := h.join(t)
		defer joiner.Close()
		go func() { ended <- Follower{Host: "forge", Out: out, Err: said}.Follow(ctx, joiner) }()
	}
	eventually(t, "every socket path", func() bool { return len(out) >= followers })
	send(t, holder, Request{Verb: Try})
	until(t, holder, "a working link", func(e Event) bool {
		if e.State != Up {
			t.Fatalf("a holder of a working link was told %+v", e)
		}
		return e.Tried
	})
	time.Sleep(300 * time.Millisecond)
	cancel()
	for range followers {
		if err := <-ended; err != nil {
			t.Error(err)
		}
	}
	if len(out) != followers || len(said) != followers || len(h.runs("signin")) != 1 {
		t.Fatalf("%d paths, %d announcements and %d sign-ins", len(out), len(said), len(h.runs("signin")))
	}
}

// Catches holders that come and go on a working link putting off its first retry
// when it is lost.
func TestInterruptedJoinersDoNotSlowALaterRetry(t *testing.T) {
	shortFirstRetry(t, 400*time.Millisecond)
	h := newHost(t)
	holder := h.connected(t)
	defer holder.Close()
	h.does(t, "relay", "freezes")
	for range 8 {
		relays := len(h.runs("relay"))
		joiner := h.join(t)
		send(t, joiner, Request{Verb: Try})
		eventually(t, "its attempt", func() bool { return len(h.runs("relay")) > relays })
		joiner.Close()
	}
	h.does(t, "relay", "")
	h.drop(t)
	until(t, holder, "the loss", is(Retrying))
	lost := time.Now()
	until(t, holder, "the link to come back", is(Up))
	if took := time.Since(lost); took > 5*firstRetry {
		t.Fatalf("the first retry took %v", took)
	}
}

// Catches a holder suspended by its shell filling memory, or missing the news
// that follows ssh's words.
func TestAStalledHolderLosesOnlyOutput(t *testing.T) {
	near, far := net.Pipe()
	defer far.Close()
	m := newMember(near)
	defer m.close()
	for range 100 {
		m.send(Event{Kind: KindOutput, Output: make([]byte, outputKept/10)})
	}
	m.send(Event{Kind: KindState, State: Stopped})
	if len(m.queue) != 11 || m.queue[10].State != Stopped {
		t.Fatalf("%d messages are waiting", len(m.queue))
	}
}
