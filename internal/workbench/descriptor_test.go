package workbench

import (
	"encoding/json"
	"errors"
	"net"
	"os"
	"path/filepath"
	"testing"
	"time"
)

// served is a socket something answers on, beside its gRPC endpoint.
func served(t *testing.T) (socket string, end func()) {
	t.Helper()
	socket, err := NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	var listeners []net.Listener
	end = func() {
		for _, listener := range listeners {
			_ = listener.Close()
		}
	}
	t.Cleanup(end)
	for _, path := range []string{socket, GRPCPath(socket)} {
		listener, err := net.Listen("unix", path)
		if err != nil {
			t.Fatal(err)
		}
		listeners = append(listeners, listener)
		go func() {
			for {
				conn, err := listener.Accept()
				if err != nil {
					return
				}
				_ = conn.Close()
			}
		}()
	}
	return socket, end
}

func ownSockets(t *testing.T) {
	t.Helper()
	root, err := os.MkdirTemp("/tmp", "qrdesc")
	if err != nil {
		t.Fatal(err)
	}
	previous := SetSocketRootForTest(root)
	t.Cleanup(func() { SetSocketRootForTest(previous); _ = os.RemoveAll(root) })
}

// Catches a start at login that takes the endpoint from a daemon with agents
// running, and one that never gives way once that daemon has gone.
func TestAManagedDaemonPublishesOnlyOverADeadOrWillingOne(t *testing.T) {
	ownSockets(t)
	first, end := served(t)
	second, _ := served(t)
	if err := Publish(first); err != nil {
		t.Fatal(err)
	}
	if err := PublishManaged(second); !errors.Is(err, ErrDaemonServing) || !Published(first) {
		t.Fatalf("publishing over a live daemon = %v, first still published %v", err, Published(first))
	}
	if err := BeginHandingOver(first); err != nil {
		t.Fatal(err)
	}
	if d := Discover(); d.Socket != first || d.Managed {
		t.Fatalf("a daemon handing over is found as %+v", d)
	}
	if err := PublishManaged(second); err != nil {
		t.Fatal(err)
	}
	if d := Discover(); d.Socket != second || !d.Managed || d.GRPC == "" {
		t.Fatalf("the managed daemon is found as %+v", d)
	}
	if d, err := Look(); err != nil || !d.Managed {
		t.Fatalf("status sees %+v, %v", d, err)
	}
	Unpublish(second)
	if err := Publish(first); err != nil {
		t.Fatal(err)
	}
	end()
	if err := PublishManaged(second); err != nil {
		t.Fatalf("publishing over a dead daemon = %v", err)
	}
}

// Catches a daemon that a launcher started taking the endpoint from one that
// systemd started meanwhile, one that does its work before it knows, and one
// that can no longer replace a daemon that systemd does not run.
func TestADetachedDaemonNeverPublishesOverALiveManagedOne(t *testing.T) {
	ownSockets(t)
	managed, end := served(t)
	detached, _ := served(t)
	next, _ := served(t)
	worked := 0
	work := func() error { worked++; return nil }
	if err := PublishManaged(managed); err != nil {
		t.Fatal(err)
	}
	if err := Claim(detached, work); !errors.Is(err, ErrDaemonServing) || worked != 0 {
		t.Fatalf("claiming over a managed daemon = %v, after %d pieces of work", err, worked)
	}
	if err := Restore(detached); err != nil {
		t.Fatal(err)
	}
	if d := Discover(); d.Socket != managed || !d.Managed {
		t.Fatalf("the managed daemon is found as %+v", d)
	}
	end()
	if err := Claim(detached, work); err != nil || worked != 1 || !Published(detached) {
		t.Fatalf("claiming from a dead managed daemon = %v, after %d pieces of work", err, worked)
	}
	if err := BeginHandingOver(detached); err != nil {
		t.Fatal(err)
	}
	if err := Claim(next, work); err != nil || !Published(next) {
		t.Fatalf("claiming over a detached daemon = %v", err)
	}
}

// Catches a daemon on its way out marking the one that has taken over as stopped.
func TestAStopIsNotMarkedBesideALiveDaemon(t *testing.T) {
	ownSockets(t)
	leaving, _ := served(t)
	next, end := served(t)
	if err := errors.Join(Publish(next), MarkStoppedBy(leaving)); err != nil || MarkedStopped() {
		t.Fatalf("marking beside a live daemon = %v, marked %v", err, MarkedStopped())
	}
	end()
	if err := MarkStoppedBy(leaving); err != nil || !MarkedStopped() {
		t.Fatalf("marking with none = %v, marked %v", err, MarkedStopped())
	}
}

// Catches a daemon publishing while another is at the work that goes before it,
// and one that fails at that work being published.
func TestNobodyPublishesDuringTheWorkBeforeAClaim(t *testing.T) {
	ownSockets(t)
	detached, _ := served(t)
	managed, _ := served(t)
	failed := errors.New("no")
	if err := Claim(detached, func() error { return failed }); !errors.Is(err, failed) || Published(detached) {
		t.Fatalf("claiming with work that fails = %v, published %v", err, Published(detached))
	}
	lost := make(chan error, 1)
	err := Claim(detached, func() error {
		go func() { lost <- PublishManaged(managed) }()
		select {
		case err := <-lost:
			return errors.Join(errors.New("another daemon did not wait"), err)
		case <-time.After(200 * time.Millisecond):
			return nil
		}
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := <-lost; !errors.Is(err, ErrDaemonServing) || !Published(detached) {
		t.Fatalf("the daemon that waited got %v", err)
	}
}

// Catches a mark that outlives a failed move, or that a dead writer leaves for
// the next daemon to be displaced by.
func TestTheMarkEndsWithTheMoveOrItsWriter(t *testing.T) {
	ownSockets(t)
	first, end := served(t)
	second, endSecond := served(t)
	third, _ := served(t)
	if err := errors.Join(Publish(first), BeginHandingOver(first)); err != nil {
		t.Fatal(err)
	}
	if next, err := EndHandingOver(first); err != nil || next != "" {
		t.Fatalf("a move that nobody took up ended with %q, %v", next, err)
	}
	if err := PublishManaged(second); !errors.Is(err, ErrDaemonServing) {
		t.Fatalf("publishing after the mark was cleared = %v", err)
	}

	if err := errors.Join(BeginHandingOver(first), PublishManaged(second)); err != nil {
		t.Fatal(err)
	}
	if next, err := EndHandingOver(first); err != nil || next != second || !Published(second) {
		t.Fatalf("a move that was taken up ended with %q, %v", next, err)
	}
	endSecond()
	if next, err := EndHandingOver(first); err != nil || next != "" || !Published(first) {
		t.Fatalf("after the successor died, %q, %v, first published %v", next, err, Published(first))
	}

	if err := BeginHandingOver(first); err != nil {
		t.Fatal(err)
	}
	end()
	if d := Discover(); d.Socket != "" {
		t.Fatalf("a dead daemon's mark is still found as %+v", d)
	}
	if err := errors.Join(Publish(third), BeginHandingOver(third)); err != nil {
		t.Fatal(err)
	}
	if err := BeginHandingOver(first); !errors.Is(err, ErrWorkbenchUnreachable) {
		t.Fatalf("marking a daemon that is not published = %v", err)
	}
}

// Catches a descriptor that the last release cannot read, which would make it
// start a second daemon, and one left behind when a marked daemon goes.
func TestOlderBuildsReadTheNewDescriptor(t *testing.T) {
	ownSockets(t)
	socket, _ := served(t)
	path := filepath.Join(socketDir(), activeName)
	for _, publish := range []func() error{
		func() error { return PublishManaged(socket) },
		func() error { return BeginHandingOver(socket) },
	} {
		if err := publish(); err != nil {
			t.Fatal(err)
		}
		body, err := os.ReadFile(path)
		if err != nil {
			t.Fatal(err)
		}
		var old struct {
			Version int    `json:"version"`
			Socket  string `json:"socket"`
			PID     int    `json:"pid"`
		}
		if err := json.Unmarshal(body, &old); err != nil || old.Version != 2 || old.Socket != socket || old.PID != os.Getpid() {
			t.Fatalf("an older build reads %s as %+v, %v", body, old, err)
		}
	}
	Unpublish(socket)
	if _, err := os.Stat(path); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("a marked, managed descriptor outlived its daemon: %v", err)
	}
	if err := RestoreManaged(socket); err != nil || !Discover().Managed {
		t.Fatalf("a restored managed daemon is found as %+v, %v", Discover(), err)
	}
}
