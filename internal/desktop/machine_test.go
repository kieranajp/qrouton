package desktop

import (
	"context"
	"errors"
	"slices"
	"testing"
)

type scriptedOpener func(ctx context.Context, host, asker string) error

func (o scriptedOpener) Open(ctx context.Context, host, asker string) error {
	return o(ctx, host, asker)
}

func machineFor(t *testing.T, open scriptedOpener) (m *Machine, quits *int) {
	t.Helper()
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	quits = new(int)
	return &Machine{opener: open, emit: newFakeRenderer().Emit, quit: func() { *quits++ }}, quits
}

// Catches a window that closes before its replacement is up, or stays beside it.
func TestMachineConnectQuitsOnceTheNewWindowIsReady(t *testing.T) {
	var quits *int
	var m *Machine
	m, quits = machineFor(t, func(_ context.Context, host, _ string) error {
		if *quits != 0 || !m.View().Connecting {
			t.Errorf("while opening %s: %d quits, view %+v", host, *quits, m.View())
		}
		return nil
	})
	quit := m.quit
	m.quit = func() {
		if quit(); !m.View().Connecting {
			t.Error("a closing window would take another connection")
		}
	}
	if err := m.Connect("forge"); err != nil || *quits != 1 {
		t.Fatalf("connect = %v after %d quits", err, *quits)
	}
	if got := m.View().Recent; !slices.Equal(got, []string{"forge"}) {
		t.Fatalf("recent hosts = %q", got)
	}
}

// Catches a failed or cancelled attempt that takes the working window with it,
// loses its reason, or blocks the next attempt.
func TestMachineConnectLeavesTheWindowAfterAFailureOrACancel(t *testing.T) {
	refused := errors.New("no route to host")
	m, quits := machineFor(t, func(context.Context, string, string) error { return refused })
	for range 2 {
		if err := m.Connect("forge"); !errors.Is(err, refused) {
			t.Fatalf("a failed attempt = %v", err)
		}
	}
	started := make(chan struct{})
	m.opener = scriptedOpener(func(ctx context.Context, _, _ string) error {
		close(started)
		<-ctx.Done()
		return ctx.Err()
	})
	done := make(chan error)
	go func() { done <- m.Connect("forge") }()
	<-started
	if err := m.Connect("vm"); !errors.Is(err, ErrConnecting) {
		t.Fatalf("a second attempt at once = %v", err)
	}
	if _, _, err := m.begin(t.Context(), false); !errors.Is(err, ErrConnecting) {
		t.Fatalf("a late retry took over from a connection: %v", err)
	}
	m.Cancel()
	if err := <-done; !errors.Is(err, context.Canceled) {
		t.Fatalf("a cancelled attempt = %v", err)
	}
	if view := m.View(); *quits != 0 || view.Connecting || len(view.Recent) != 0 {
		t.Fatalf("%d quits and the view %+v", *quits, view)
	}
}

// Catches a window that closes during an attempt and leaves it running, to
// open a window later or to answer ssh with nothing.
func TestMachineQuitEndsAnAttempt(t *testing.T) {
	started, ended := make(chan struct{}), make(chan error, 1)
	m, _ := machineFor(t, func(ctx context.Context, _, _ string) error {
		close(started)
		<-ctx.Done()
		return ctx.Err()
	})
	quit := m.quitWith(func() {}, newFakeRenderer())
	go func() { ended <- m.Connect("forge") }()
	<-started
	quit()
	if err := <-ended; !errors.Is(err, context.Canceled) {
		t.Fatalf("the attempt ended with %v", err)
	}
}
