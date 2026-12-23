package api

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"testing/synctest"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/session"
	"google.golang.org/grpc/metadata"
)

type terminalLauncher struct {
	fakeLauncher
	shell []string
}

func (l *terminalLauncher) Shell(string) []string { return l.shell }

func serveTerminals(t *testing.T, shell ...string) (*terminalService, string, string) {
	t.Helper()
	root := t.TempDir()
	path := filepath.Join(root, "octopus")
	if err := os.Mkdir(path, 0755); err != nil {
		t.Fatal(err)
	}
	if err := session.WriteManifest(path, session.Manifest{Slug: "octopus", Mode: session.ModeAssistant}); err != nil {
		t.Fatal(err)
	}
	h := NewHub()
	kernel := core.New(core.Options{Root: root, Config: &config.Config{Root: root}, Launcher: &terminalLauncher{shell: shell}}, NewRemote(h), h)
	t.Cleanup(kernel.Shutdown)
	if err := kernel.OpenSession(path, false); err != nil {
		t.Fatal(err)
	}
	id := kernel.Windows.Terminals("octopus")[0].ID
	tab, err := kernel.Windows.OpenShell("octopus")
	if err != nil {
		t.Fatal(err)
	}
	return &terminalService{core: kernel, hub: h}, id, tab
}

func observer(t *testing.T, h *Hub) (context.Context, *subscriber) {
	t.Helper()
	id := h.add(client{})
	sub, _, _, _ := h.subscribe(id, 0)
	return metadata.NewIncomingContext(t.Context(), metadata.Pairs(ClientHeader, id)), sub
}

func acquire(t *testing.T, s *terminalService, ctx context.Context, id string, takeover bool) uint64 {
	t.Helper()
	resp, err := s.AcquireControl(ctx, &qroutonv1.AcquireControlRequest{TerminalId: id, Lifetime: s.hub.lifetime(id), Size: &qroutonv1.TerminalSize{Cols: 80, Rows: 24}, Takeover: takeover})
	if err != nil || resp.GetGeneration() == 0 {
		t.Fatalf("acquire %s = %v, %v", id, resp, err)
	}
	return resp.GetGeneration()
}

// Taking the conversation twice must not revive the first grant. The
// independently driven shell keeps taking input throughout.
func TestControlFencesAnEarlierGrantEvenFromTheCurrentDriver(t *testing.T) {
	s, id, tab := serveTerminals(t, "/bin/cat")
	a, stream := observer(t, s.hub)
	b, _ := observer(t, s.hub)
	for _, ctx := range []context.Context{a, b} {
		for _, terminal := range []string{id, tab} {
			r, err := s.Attach(ctx, &qroutonv1.AttachRequest{TerminalId: terminal})
			if err != nil || r.GetGeneration() != 0 || r.GetLifetime() == "" {
				t.Fatalf("idle attach = %v, %v", r, err)
			}
		}
	}
	for _, term := range s.core.Windows.Terminals("octopus") {
		if term.Size != nil {
			t.Fatalf("observer launched %s", term.ID)
		}
	}
	life := s.hub.lifetime(id)
	first := acquire(t, s, a, id, false)
	shell := acquire(t, s, a, tab, false)
	size := &qroutonv1.TerminalSize{Cols: 120, Rows: 40}
	if _, err := s.AcquireControl(b, &qroutonv1.AcquireControlRequest{TerminalId: id, Lifetime: life, Size: size}); err != ErrTerminalBusy {
		t.Fatalf("contended acquire = %v", err)
	}
	if _, err := s.Resize(b, &qroutonv1.ResizeRequest{TerminalId: id, Lifetime: life, Generation: first, Size: size}); err != ErrNoControl {
		t.Fatalf("observer resize = %v", err)
	}
	if got := s.core.Windows.Terminals("octopus")[0].Size; got == nil || got.Cols != 80 || got.Rows != 24 {
		t.Fatalf("observer changed size to %v", got)
	}
	acquire(t, s, b, id, true)
	if _, err := s.Write(a, &qroutonv1.WriteRequest{TerminalId: tab, Lifetime: s.hub.lifetime(tab), Generation: shell, Data: []byte("shell\n")}); err != nil {
		t.Fatal(err)
	}
	last := acquire(t, s, a, id, true)
	if last == first {
		t.Fatal("takeover reused a grant")
	}
	stale := &qroutonv1.WriteRequest{TerminalId: id, Lifetime: life, Generation: first, Data: []byte("stale")}
	if _, err := s.Write(a, stale); err != ErrNoControl {
		t.Fatalf("late write = %v", err)
	}
	if err := s.fixedLine(a, stale)(id, []byte("line")); err != ErrNoControl {
		t.Fatalf("late fixed send = %v", err)
	}
	if _, err := s.ReleaseControl(a, &qroutonv1.ReleaseControlRequest{TerminalId: id, Lifetime: life, Generation: first}); err != ErrNoControl {
		t.Fatalf("late release = %v", err)
	}
	if _, err := s.Write(a, &qroutonv1.WriteRequest{TerminalId: id, Lifetime: "previous", Generation: last}); err != ErrLifetime {
		t.Fatalf("previous lifetime = %v", err)
	}
	s.hub.unsubscribe(stream)
	if _, err := s.Write(a, stale); err != ErrNoSubscriber {
		t.Fatalf("disconnected = %v", err)
	}
	s.hub.subscribe(stream.client, 0)
	resumed, err := s.Attach(a, &qroutonv1.AttachRequest{TerminalId: id, Lifetime: life})
	if err != nil || resumed.GetGeneration() != last {
		t.Fatalf("resumed = %v, %v", resumed, err)
	}
	if _, err := s.ReleaseControl(a, &qroutonv1.ReleaseControlRequest{TerminalId: id, Lifetime: life, Generation: last}); err != nil {
		t.Fatal(err)
	}
	acquire(t, s, b, id, false)
	if err := s.core.Windows.Close(tab); err != nil {
		t.Fatal(err)
	}
	s.hub.mu.Lock()
	defer s.hub.mu.Unlock()
	if s.hub.controls[tab] != nil {
		t.Fatal("retained a closed terminal")
	}
	for _, sub := range s.hub.subs {
		if sub.attached[tab] != nil {
			t.Fatal("retained a closed subscription")
		}
	}
}

func TestExitAndWrappedReplayOnlyReachObservers(t *testing.T) {
	s, _, id := serveTerminals(t, "/bin/sh", "-c", "head -c 300000 /dev/zero; exit 7")
	a, stream := observer(t, s.hub)
	b, detached := observer(t, s.hub)
	life := s.hub.lifetime(id)
	for _, ctx := range []context.Context{a, b} {
		if _, err := s.Attach(ctx, &qroutonv1.AttachRequest{TerminalId: id}); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := s.Detach(b, &qroutonv1.DetachRequest{TerminalId: id, Lifetime: life}); err != nil {
		t.Fatal(err)
	}
	acquire(t, s, a, id, false)
	deadline := time.After(5 * time.Second)
	var end uint64
	for {
		select {
		case event := <-stream.queue:
			if out := event.GetTerminalOutput(); out != nil {
				if out.GetOffset() != end || out.GetLifetime() != life {
					t.Fatalf("at %d, received %d (%q)", end, out.GetOffset(), out.GetLifetime())
				}
				end += uint64(len(out.GetData()))
				if _, err := s.Ack(a, &qroutonv1.AckRequest{TerminalId: id, Lifetime: life, Offset: end}); err != nil {
					t.Fatal(err)
				}
			}
			if exit := event.GetTerminalExit(); exit != nil {
				if exit.GetCode() != 7 || end != 300000 || exit.GetLifetime() != life {
					t.Fatalf("exit %v after %d bytes", exit, end)
				}
				goto exited
			}
		case <-deadline:
			t.Fatal("no exit")
		}
	}
exited:
	for len(detached.queue) > 0 {
		e := <-detached.queue
		if e.GetTerminalExit() != nil || len(e.GetTerminalOutput().GetData()) > 0 {
			t.Fatal("detached stream got live output")
		}
	}
	zero := uint64(0)
	if _, err := s.Attach(b, &qroutonv1.AttachRequest{TerminalId: id, FromOffset: &zero}); err != ErrLifetime {
		t.Fatalf("unscoped offset = %v", err)
	}
	if _, err := s.Attach(b, &qroutonv1.AttachRequest{TerminalId: id, FromOffset: &zero, Lifetime: life}); err != nil {
		t.Fatal(err)
	}
	for len(detached.queue) > 0 {
		if out := (<-detached.queue).GetTerminalOutput(); out != nil {
			if !out.GetReplay() || !out.GetReset_() || out.GetOffset() != end-core.WindowScrollback || len(out.GetData()) != core.WindowScrollback || out.GetExitCode() != 7 {
				t.Fatalf("wrapped replay at %d with %d bytes, exit %d", out.GetOffset(), len(out.GetData()), out.GetExitCode())
			}
			return
		}
	}
	t.Fatal("no replay")
}

func TestGraceExpiryReleasesOnlyWhatTheDroppedDriverStillOwns(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		h := NewHub()
		_, a := observer(t, h)
		_, b := observer(t, h)
		for _, id := range []string{"conversation", "shell"} {
			h.controls[id] = &control{owner: a.client, revision: 1}
			b.attached[id] = &feed{sub: b, id: id}
		}
		h.unsubscribe(a)
		time.Sleep(clientGrace / 2)
		h.mu.Lock()
		h.transferLocked("conversation", h.controls["conversation"], b.client)
		h.mu.Unlock()
		time.Sleep(clientGrace)
		synctest.Wait()
		if h.controls["conversation"].generation(b.client) != 2 || h.controls["shell"].owner != "" {
			t.Fatal("expiry took the wrong terminal")
		}
		if got := (<-b.queue).GetTerminalControl(); got.GetGeneration() != 2 {
			t.Fatalf("takeover = %v", got)
		}
		if got := (<-b.queue).GetTerminalControl(); got.GetTerminalId() != "shell" || got.GetControlled() {
			t.Fatalf("release = %v", got)
		}
	})
}

func TestAStreamLostWhileSizingCannotLeaveTheOldDriverInControl(t *testing.T) {
	h := NewHub()
	_, a := observer(t, h)
	_, b := observer(t, h)
	c := &control{owner: a.client, revision: 1}
	h.controls["tab"] = c
	h.unsubscribe(b)
	h.mu.Lock()
	defer h.mu.Unlock()
	if err := h.finishDriveLocked("tab", c, b.client); err != nil || c.owner != b.client || c.revision != 2 {
		t.Fatalf("takeover during grace left %q at revision %d, %v", c.owner, c.revision, err)
	}
	h.transferLocked("tab", c, a.client)
	delete(h.byID, b.client)
	if err := h.finishDriveLocked("tab", c, b.client); err != ErrNoSubscriber || c.owner != "" {
		t.Fatalf("takeover after expiry left %q in control, %v", c.owner, err)
	}
}

const deaf = `stty raw -echo; echo deaf; exec sleep 600`

// blockedWrite fills a terminal whose child reads nothing and returns once the
// write is stuck.
func blockedWrite(t *testing.T, s *terminalService, ctx context.Context, sub *subscriber, tab string, generation uint64) <-chan error {
	t.Helper()
	for deadline := time.After(10 * time.Second); ; {
		select {
		case event := <-sub.queue:
			if strings.Contains(string(event.GetTerminalOutput().GetData()), "deaf") {
				return stuckWrite(t, s, ctx, tab, generation)
			}
		case <-deadline:
			t.Fatal("the child never stopped reading")
		}
	}
}

func stuckWrite(t *testing.T, s *terminalService, ctx context.Context, tab string, generation uint64) <-chan error {
	t.Helper()
	done := make(chan error, 1)
	go func() {
		_, err := s.Write(ctx, &qroutonv1.WriteRequest{TerminalId: tab, Lifetime: s.hub.lifetime(tab), Generation: generation, Data: make([]byte, 1<<20)})
		done <- err
	}()
	select {
	case err := <-done:
		t.Fatalf("a write nobody reads returned %v", err)
	case <-time.After(300 * time.Millisecond):
	}
	return done
}

func within(t *testing.T, what string, call func() error) {
	t.Helper()
	done := make(chan error, 1)
	go func() { done <- call() }()
	select {
	case err := <-done:
		if err != nil {
			t.Fatalf("%s = %v", what, err)
		}
	case <-time.After(5 * time.Second):
		t.Fatalf("%s waited on the blocked write", what)
	}
}

// Catches a takeover, release, detach or resize that waits for input the old
// driver has stuck in the PTY, and queued input that outlives its grant.
func TestControlMovesWhileAWriteIsBlocked(t *testing.T) {
	s, _, tab := serveTerminals(t, "/bin/sh", "-c", deaf)
	a, stream := observer(t, s.hub)
	b, _ := observer(t, s.hub)
	for _, ctx := range []context.Context{a, b} {
		if _, err := s.Attach(ctx, &qroutonv1.AttachRequest{TerminalId: tab}); err != nil {
			t.Fatal(err)
		}
	}
	life, size := s.hub.lifetime(tab), &qroutonv1.TerminalSize{Cols: 120, Rows: 40}
	old := acquire(t, s, a, tab, false)
	stuck := blockedWrite(t, s, a, stream, tab, old)
	queued := make(chan error, 1)
	go func() {
		_, err := s.Write(a, &qroutonv1.WriteRequest{TerminalId: tab, Lifetime: life, Generation: old, Data: []byte("queued")})
		queued <- err
	}()
	var taken uint64
	within(t, "a takeover", func() error {
		resp, err := s.AcquireControl(b, &qroutonv1.AcquireControlRequest{TerminalId: tab, Lifetime: life, Size: size, Takeover: true})
		taken = resp.GetGeneration()
		return err
	})
	if _, err := s.Write(a, &qroutonv1.WriteRequest{TerminalId: tab, Lifetime: life, Generation: old, Data: []byte("late")}); err != ErrNoControl {
		t.Fatalf("the old driver's later write = %v", err)
	}
	within(t, "a resize", func() error {
		_, err := s.Resize(b, &qroutonv1.ResizeRequest{TerminalId: tab, Lifetime: life, Generation: taken, Size: size})
		return err
	})
	within(t, "a release", func() error {
		_, err := s.ReleaseControl(b, &qroutonv1.ReleaseControlRequest{TerminalId: tab, Lifetime: life, Generation: taken})
		return err
	})
	within(t, "a detach", func() error {
		_, err := s.Detach(b, &qroutonv1.DetachRequest{TerminalId: tab, Lifetime: life})
		return err
	})
	within(t, "closing the tab", func() error { return s.core.Windows.Close(tab) })
	within(t, "the blocked write's end", func() error { <-stuck; return nil })
	if err := <-queued; err != ErrNoControl {
		t.Fatalf("input queued before the takeover = %v", err)
	}
}

// Catches a server that cannot stop while a terminal has input nobody reads:
// it waits for every handler, and the PTY only goes once the server has.
func TestABlockedWriteEndsWithItsCaller(t *testing.T) {
	s, _, tab := serveTerminals(t, "/bin/sh", "-c", deaf)
	ctx, sub := observer(t, s.hub)
	if _, err := s.Attach(ctx, &qroutonv1.AttachRequest{TerminalId: tab}); err != nil {
		t.Fatal(err)
	}
	generation := acquire(t, s, ctx, tab, false)
	calling, cancel := context.WithCancel(ctx)
	stuck := blockedWrite(t, s, calling, sub, tab, generation)
	cancel()
	within(t, "the abandoned write", func() error { <-stuck; return nil })
	s.core.Shutdown()
	within(t, "the write's goroutine", func() error { s.writes.Wait(); return nil })
	s.hub.unsubscribe(sub)
}
