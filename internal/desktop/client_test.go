package desktop

import (
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

// A workbench with no clipboard command answers the page with the sentinel for
// the copy it was asked for, rather than an empty argv reaching exec.
func TestCopyAssetWithNoClipboardCommandReturnsTheSentinel(t *testing.T) {
	r := newFakeRenderer()
	opts, _ := testOptions(t)
	kernel := testWorkbench(t, r, &opts)
	reg := kernel.Sessions
	assets := filepath.Join(opts.SessionRoot, "thoughts", "assets")
	if err := os.MkdirAll(assets, 0o755); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"shot.png", "sim.mov"} {
		if err := os.WriteFile(filepath.Join(assets, name), []byte("x"), 0o644); err != nil {
			t.Fatal(err)
		}
	}

	startWorkbench(t, r, kernel, opts)
	<-r.opened
	shownSession(t, reg)

	slug := filepath.Base(opts.SessionRoot)
	page := &Sessions{sessions: opts.served.Load().sessions}
	if err := page.CopyAsset(slug, filepath.Join(assets, "shot.png")); !errors.Is(err, core.ErrNoCopyImageCommand) {
		t.Fatalf("copying an image with nothing to run = %v, want ErrNoCopyImageCommand", err)
	}
	if err := page.CopyAsset(slug, filepath.Join(assets, "sim.mov")); !errors.Is(err, core.ErrNoCopyFileCommand) {
		t.Fatalf("copying a video with nothing to run = %v, want ErrNoCopyFileCommand", err)
	}
}

// A window left titled for the previous session names the wrong work.
func TestShowingASessionRetitlesTheWindow(t *testing.T) {
	r := newFakeRenderer()
	opts, _ := testOptions(t)
	kraken := sessionDir(t, opts.Root, "kraken")
	kernel := testWorkbench(t, r, &opts)
	reg := kernel.Sessions
	startWorkbench(t, r, kernel, opts)
	<-r.opened
	shownSession(t, reg)
	title := func() string {
		r.mu.Lock()
		defer r.mu.Unlock()
		return r.titles[mainWindowName]
	}

	waitFor(t, "the window titled for the first session", func() bool { return title() == windowTitle("", opts.SessionRoot) })
	if err := reg.Show("kraken"); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the window titled for the session switched to", func() bool { return title() == windowTitle("", kraken) })
}

// Refusing after writing would leave a fresh config.json behind for a button
// that did nothing.
func TestOpenConfigWithNoOpenTextCommandWritesNothing(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	r := newFakeRenderer()
	opts := &Options{Config: &config.Config{}, Launcher: newStubBoot()}
	s := &Settings{settings: translate(t, testWorkbench(t, r, opts), opts, r).settings}
	if err := s.OpenConfig(); !errors.Is(err, core.ErrNoOpenTextCommand) {
		t.Fatalf("OpenConfig without a command = %v, want ErrNoOpenTextCommand", err)
	}
	if _, err := os.Stat(config.Path()); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("a refused OpenConfig left config.json behind: %v", err)
	}
}

// plantNotifyScript leaves a session script that would create marker if run.
func plantNotifyScript(t *testing.T, root, marker string) {
	t.Helper()
	script := sessionpaths.NotifyScript(root)
	if err := os.MkdirAll(filepath.Dir(script), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(script, []byte("#!/bin/sh\ntouch "+marker+"\n"), 0o755); err != nil {
		t.Fatal(err)
	}
}

func exists(path string) bool {
	_, err := os.Stat(path)
	return err == nil
}

// Catches the window running a file the session holds, which its agent can write.
func TestTheLocalChimeRunsTheBuiltInSoundAndNothingFromTheSession(t *testing.T) {
	root, dir := t.TempDir(), t.TempDir()
	planted, rung := filepath.Join(dir, "planted"), filepath.Join(dir, "rung")
	plantNotifyScript(t, root, planted)
	boot := newStubBoot()
	boot.chime = []string{"/bin/sh", "-c", "touch " + rung}

	newLocalClient(newFakeRenderer(), boot, nil).Chime(root)
	waitFor(t, "the built-in sound to run", func() bool { return exists(rung) || exists(planted) })
	time.Sleep(50 * time.Millisecond)
	if exists(planted) {
		t.Fatal("the chime ran the session's own script")
	}
}

// The page shows a refusal's text and the core tests it against ErrUnavailable,
// so each capability sentinel must keep its words and gain the match.
func TestEveryCapabilitySentinelKeepsItsTextAndIsUnavailable(t *testing.T) {
	for err, text := range map[error]string{
		core.ErrNoRevealCommand:    "workbench has no command to reveal a session's directory with",
		core.ErrNoOpenTextCommand:  "workbench has no command to open a file in a text editor",
		core.ErrNoCopyImageCommand: "workbench has no command to copy an image to the clipboard with",
		core.ErrNoCopyFileCommand:  "workbench has no command to copy a file to the clipboard with",
		core.ErrNoDirectoryPicker:  "workbench has no directory picker to choose a sessions root with",
	} {
		if err.Error() != text || !errors.Is(err, core.ErrUnavailable) {
			t.Errorf("%q: text %q, unavailable %v", text, err.Error(), errors.Is(err, core.ErrUnavailable))
		}
	}
	client := newLocalClient(newFakeRenderer(), newStubBoot(), nil)
	for name, call := range map[string]func() error{
		"reveal":     func() error { return client.Reveal("/") },
		"open text":  func() error { return client.OpenText("/") },
		"copy image": func() error { return client.CopyImage("/") },
		"copy file":  func() error { return client.CopyFile("/") },
		"choose":     func() error { _, err := client.ChooseDirectory(false); return err },
	} {
		if err := call(); !errors.Is(err, core.ErrUnavailable) {
			t.Errorf("%s with nothing to run = %v, want ErrUnavailable", name, err)
		}
	}
	for _, capability := range []core.Capability{core.CapabilityReveal, core.CapabilityOpenText,
		core.CapabilityCopyImage, core.CapabilityCopyFile, core.CapabilityChooseDirectory} {
		if client.Supports(capability) {
			t.Errorf("a client with nothing to run claims %q", capability)
		}
	}
}

// The tool's own words are the only account of a failed open the page gets.
func TestAFailedOpenConfigCarriesWhatTheToolSaid(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	boot := newStubBoot()
	boot.openText = func(string) []string {
		return []string{"/bin/sh", "-c", "echo no application knows .json >&2; exit 4"}
	}
	r := newFakeRenderer()
	opts := &Options{Config: &config.Config{}, Launcher: boot}
	s := &Settings{settings: translate(t, testWorkbench(t, r, opts), opts, r).settings}

	err := s.OpenConfig()
	if !errors.Is(err, core.ErrOpenConfig) || err.Error() != "config.json could not be opened: no application knows .json" {
		t.Fatalf("OpenConfig = %v", err)
	}
}

// Catches OpenConfig waiting on an opener that stays with its editor, as
// xdg-open does with no desktop environment: the call through the stream, and
// Close's wait for every handler, would last until the editor or the answer bound.
func TestAnOpenerThatStaysWithItsEditorDoesNotHoldClose(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	pid := filepath.Join(t.TempDir(), "pid")
	boot := newStubBoot()
	boot.openText = func(string) []string {
		return []string{"/bin/sh", "-c", "echo $$ > " + pid + "; exec /bin/sleep 20"}
	}
	r := newFakeRenderer()
	opts := &Options{Config: &config.Config{}, Launcher: boot}
	in := translate(t, testWorkbench(t, r, opts), opts, r)
	s := &Settings{settings: in.settings}

	opened := make(chan error, 1)
	go func() { opened <- s.OpenConfig() }()
	var editor int
	waitFor(t, "the opener to start", func() bool {
		b, err := os.ReadFile(pid)
		if err != nil || !strings.HasSuffix(string(b), "\n") {
			return false
		}
		editor, err = strconv.Atoi(strings.TrimSpace(string(b)))
		return err == nil
	})
	t.Cleanup(func() { _ = syscall.Kill(editor, syscall.SIGKILL) })
	select {
	case err := <-opened:
		if err != nil {
			t.Fatalf("OpenConfig with the opener still running = %v, want opened", err)
		}
	case <-time.After(openTextGrace + 5*time.Second):
		t.Fatal("OpenConfig waited for the editor the opener stayed with")
	}

	closed := make(chan struct{})
	go func() {
		in.Close()
		close(closed)
	}()
	select {
	case <-closed:
	case <-time.After(openTextGrace + 5*time.Second):
		t.Fatal("Close waited for the editor the opener stayed with")
	}
}

// Catches a host's window offering the daemon there a file action, or running
// one that a daemon sends anyway.
func TestARemoteWindowRunsNothingHere(t *testing.T) {
	boot := newStubBoot()
	boot.chime = []string{"/bin/true"}
	local := newLocalClient(newFakeRenderer(), boot, func(bool) (string, error) { return "/here", nil })
	local.showHost("forge")
	if got := advertised(local); !slices.Equal(got, []string{string(core.CapabilityWindow), string(core.CapabilityChime)}) {
		t.Fatalf("a host's window advertises %q", got)
	}
	sent := &recordingAnswers{answers: make(chan *qroutonv1.CapabilityServiceAnswerRequest, 1)}
	a := &answerer{ctx: t.Context(), local: local, answers: sent}
	path := []byte("/etc/hostname")
	for _, req := range []*qroutonv1.CapabilityRequest{
		{Call: &qroutonv1.CapabilityRequest_Reveal{Reveal: &qroutonv1.RevealCall{Path: path}}},
		{Call: &qroutonv1.CapabilityRequest_OpenText{OpenText: &qroutonv1.OpenTextCall{Path: path}}},
		{Call: &qroutonv1.CapabilityRequest_CopyImage{CopyImage: &qroutonv1.CopyImageCall{Path: path}}},
		{Call: &qroutonv1.CapabilityRequest_CopyFile{CopyFile: &qroutonv1.CopyFileCall{Path: path}}},
	} {
		a.handle(1, req)
		if answer := <-sent.answers; !answer.GetUnavailable() {
			t.Errorf("%T was answered %v", req.GetCall(), answer)
		}
	}
}
