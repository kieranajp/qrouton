package desktop

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"sync"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"google.golang.org/grpc"
)

// recordingLocal is a machine that notes each call and fails the ones a test names.
type recordingLocal struct {
	mu      sync.Mutex
	calls   []string
	fails   map[string]error
	focused bool
}

func (l *recordingLocal) note(call string) error {
	l.mu.Lock()
	defer l.mu.Unlock()
	l.calls = append(l.calls, call)
	return l.fails[call]
}

func (l *recordingLocal) Focused() bool                 { _ = l.note("focused"); return l.focused }
func (l *recordingLocal) Raise()                        { _ = l.note("raise") }
func (l *recordingLocal) SessionShown(root string)      { _ = l.note("shown " + root) }
func (l *recordingLocal) Supports(core.Capability) bool { return true }
func (l *recordingLocal) Reveal(path string) error      { return l.note("reveal " + path) }
func (l *recordingLocal) OpenText(path string) error    { return l.note("openText " + path) }
func (l *recordingLocal) CopyImage(path string) error   { return l.note("copyImage " + path) }
func (l *recordingLocal) CopyFile(path string) error    { return l.note("copyFile " + path) }
func (l *recordingLocal) Chime(root string)             { _ = l.note("chime " + root) }

func (l *recordingLocal) last() string {
	l.mu.Lock()
	defer l.mu.Unlock()
	if len(l.calls) == 0 {
		return ""
	}
	return l.calls[len(l.calls)-1]
}

// recordingAnswers keeps each answer sent to the core.
type recordingAnswers struct {
	answers chan *qroutonv1.CapabilityServiceAnswerRequest
}

func (r *recordingAnswers) Answer(_ context.Context, in *qroutonv1.CapabilityServiceAnswerRequest, _ ...grpc.CallOption) (*qroutonv1.CapabilityServiceAnswerResponse, error) {
	r.answers <- in
	return &qroutonv1.CapabilityServiceAnswerResponse{}, nil
}

// Catches a call made on the wrong local method or path, a failure whose text
// is empty answered as a success, an unavailable tool answered as a plain
// failure, and tool output that is not UTF-8, which the answer could not carry.
func TestTheAnswererMakesEachCallOnThisMachineAndAnswersIt(t *testing.T) {
	local := &recordingLocal{focused: true, fails: map[string]error{
		"reveal /broken":  errors.New(""),
		"openText /none":  core.ErrNoOpenTextCommand,
		"copyFile /video": errors.New("osascript: no clipboard"),
		"copyImage /bad":  errors.New("sips: \xffshot.png"),
	}}
	sent := &recordingAnswers{answers: make(chan *qroutonv1.CapabilityServiceAnswerRequest, 1)}
	a := &answerer{ctx: context.Background(), local: local, answers: sent}
	for _, tc := range []struct {
		req         *qroutonv1.CapabilityRequest
		call        string
		failed      *string
		unavailable bool
		focused     bool
	}{
		{req: &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Focused{Focused: &qroutonv1.FocusedCall{}}}, call: "focused", focused: true},
		{req: &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Reveal{Reveal: &qroutonv1.RevealCall{Path: []byte("/s")}}}, call: "reveal /s"},
		{req: &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Reveal{Reveal: &qroutonv1.RevealCall{Path: []byte("/broken")}}}, call: "reveal /broken", failed: text("")},
		{req: &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_OpenText{OpenText: &qroutonv1.OpenTextCall{Path: []byte("/none")}}}, call: "openText /none",
			failed: text(core.ErrNoOpenTextCommand.Error()), unavailable: true},
		{req: &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_CopyImage{CopyImage: &qroutonv1.CopyImageCall{Path: []byte("/shot.png")}}}, call: "copyImage /shot.png"},
		{req: &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_CopyFile{CopyFile: &qroutonv1.CopyFileCall{Path: []byte("/video")}}}, call: "copyFile /video",
			failed: text("osascript: no clipboard")},
		{req: &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_CopyImage{CopyImage: &qroutonv1.CopyImageCall{Path: []byte("/bad")}}}, call: "copyImage /bad",
			failed: text("sips: \uFFFDshot.png")},
	} {
		tc.req.Id = 7
		a.handle(1, tc.req)
		got := <-sent.answers
		if local.last() != tc.call || got.GetId() != 7 || got.GetFocused() != tc.focused || got.GetUnavailable() != tc.unavailable ||
			(got.Error == nil) != (tc.failed == nil) || (tc.failed != nil && got.GetError() != *tc.failed) {
			t.Fatalf("%v made %q and answered %v", tc.req, local.last(), got)
		}
	}

	for _, tc := range []struct {
		req  *qroutonv1.CapabilityRequest
		call string
	}{
		{&qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Raise{Raise: &qroutonv1.RaiseCall{}}}, "raise"},
		{&qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_SessionShown{SessionShown: &qroutonv1.SessionShownCall{Root: []byte("/s")}}}, "shown /s"},
		{&qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Chime{Chime: &qroutonv1.ChimeCall{SessionRoot: []byte("/s")}}}, "chime /s"},
	} {
		a.handle(2, tc.req)
		waitFor(t, tc.call, func() bool { return local.last() == tc.call })
	}
	select {
	case got := <-sent.answers:
		t.Fatalf("a call that takes no answer was answered: %v", got)
	default:
	}
}

func text(s string) *string { return &s }

// Catches two session switches racing on their own goroutines and leaving the
// older session's title up.
func TestAnOlderSessionShownNeverRetitlesOverANewerOne(t *testing.T) {
	local := &recordingLocal{}
	a := &answerer{local: local}
	a.retitle(5, "/kraken")
	a.retitle(3, "/octopus")
	if got := local.last(); got != "shown /kraken" {
		t.Fatalf("the window was last titled by %q, want the newer session", got)
	}
}

// Catches a translator that answers a call inline, so a slow tool holds back
// every event behind it.
func TestEventsKeepFlowingWhileAnAnswerIsPending(t *testing.T) {
	a := newAdapterWorkbench(t)
	release := filepath.Join(t.TempDir(), "release")
	t.Cleanup(func() { _ = os.WriteFile(release, nil, 0o644) })
	a.boot.reveal = func(path string) []string {
		return []string{"/bin/sh", "-c", `printf started > "$1"; until [ -e "$2" ]; do sleep 0.01; done`, "sh", a.marker, release}
	}
	done := make(chan error, 1)
	go func() { done <- (&Sessions{sessions: a.in.sessions}).Reveal(a.slug()) }()
	a.marked(t, "started")
	hubOf(a.kernel).UIScale(77)
	waitFor(t, "the event behind the pending reveal", func() bool {
		a.r.mu.Lock()
		defer a.r.mu.Unlock()
		scale, _ := a.r.events[uiScaleEvent].(int)
		return scale == 77
	})
	if err := os.WriteFile(release, nil, 0o644); err != nil {
		t.Fatal(err)
	}
	if err := <-done; err != nil {
		t.Fatal(err)
	}
}

// Catches a call this machine cannot make that reaches the page as
// anything but the core's own refusal.
func TestAnUnsupportedCallReachesThePageAsUnavailable(t *testing.T) {
	a := newAdapterWorkbench(t)
	a.boot.reveal = nil
	err := (&Sessions{sessions: a.in.sessions}).Reveal(a.slug())
	if !errors.Is(err, core.ErrNoRevealCommand) {
		t.Fatalf("a reveal with nothing to run reached the page as %v", err)
	}
}

// Catches Focused or a chime that stops at the stream: the watched check and
// the sound both happen on this machine.
func TestFocusedAndTheChimeReachThisMachineThroughTheStream(t *testing.T) {
	a := newAdapterWorkbench(t)
	remote := wiringOf(a.kernel).remote
	a.r.inFront.Store(true)
	waitFor(t, "Focused to answer true with the window in front", remote.Focused)
	a.r.inFront.Store(false)
	if remote.Focused() {
		t.Fatal("Focused with the window behind answered true")
	}
	rung := filepath.Join(t.TempDir(), "rung")
	script := sessionpaths.NotifyScript(a.opts.SessionRoot)
	if err := os.MkdirAll(filepath.Dir(script), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(script, []byte("#!/bin/sh\ntouch "+rung+"\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	remote.Chime(a.opts.SessionRoot)
	waitFor(t, "the notify script to run", func() bool {
		_, err := os.Stat(rung)
		return err == nil
	})
}

// Catches the daemon's news stopping at the event stream.
func TestANoticeIsShownToTheUser(t *testing.T) {
	told := make(chan string, 1)
	a := &answerer{alert: func(text string) { told <- text }}
	a.handle(1, &qroutonv1.CapabilityRequest{Call: &qroutonv1.CapabilityRequest_Notice{Notice: &qroutonv1.NoticeCall{Text: "older build"}}})
	select {
	case got := <-told:
		if got != "older build" {
			t.Fatalf("the user was told %q", got)
		}
	case <-time.After(waitCeiling):
		t.Fatal("the user was told nothing")
	}
}
