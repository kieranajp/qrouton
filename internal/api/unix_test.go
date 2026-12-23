package api

import (
	"context"
	"errors"
	"net"
	"os"
	"path/filepath"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

func TestUnixListenerSharesTheWorkbenchAndStopsWithIt(t *testing.T) {
	p, _ := served(t)
	dir, err := os.MkdirTemp("/tmp", "qr-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	path := filepath.Join(dir, "client.grpc")
	if err := os.Chmod(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := p.ServeUnix(path); !errors.Is(err, ErrSocketDirectory) {
		t.Fatalf("public directory: %v", err)
	}
	if err := os.Chmod(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	if err := p.ServeUnix(path); err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(path)
	if err != nil || info.Mode().Perm() != 0o600 {
		t.Fatalf("socket = %v, %v", info, err)
	}
	if err := p.ServeUnix(path); err == nil {
		t.Fatal("took an occupied socket")
	}
	conn, err := DialUnix(path)
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	req := &qroutonv1.HelloRequest{Protocol: ProtocolVersion}
	a, err := qroutonv1.NewWorkbenchServiceClient(p.Conn).Hello(ctx, req)
	if err != nil {
		t.Fatal(err)
	}
	b, err := qroutonv1.NewWorkbenchServiceClient(conn).Hello(ctx, req)
	if err != nil || b.GetInstanceId() != a.GetInstanceId() || b.GetClientId() == a.GetClientId() {
		t.Fatalf("Hello = %v, %v, %v", a, b, err)
	}
	p.Close()
	if _, err := os.Stat(path); !os.IsNotExist(err) {
		t.Fatalf("socket after close: %v", err)
	}
	if err := p.ServeUnix(path); !errors.Is(err, core.ErrShuttingDown) {
		t.Fatalf("listen after close: %v", err)
	}
}

func privateDir(t *testing.T) string {
	t.Helper()
	dir, err := os.MkdirTemp("/tmp", "qr-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { os.RemoveAll(dir) })
	return dir
}

// Catches a crashed server's leftover socket stopping the next one, or the
// next one clearing away something that is not a dead socket.
func TestServeUnixReplacesOnlyADeadSocket(t *testing.T) {
	p, _ := served(t)
	path := filepath.Join(privateDir(t), "client.grpc")
	if err := os.WriteFile(path, []byte("notes"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := p.ServeUnix(path); err == nil {
		t.Fatal("listened over a plain file")
	}
	if body, err := os.ReadFile(path); err != nil || string(body) != "notes" {
		t.Fatalf("the plain file is now %q, %v", body, err)
	}
	_ = os.Remove(path)
	other, err := net.ListenUnix("unix", &net.UnixAddr{Name: path, Net: "unix"})
	if err != nil {
		t.Fatal(err)
	}
	other.SetUnlinkOnClose(false)
	if err := p.ServeUnix(path); err == nil {
		t.Fatal("took a live server's socket")
	}
	if conn, err := net.Dial("unix", path); err != nil {
		t.Fatalf("the live server lost its socket: %v", err)
	} else {
		_ = conn.Close()
	}
	_ = other.Close()
	if err := p.ServeUnix(path); err != nil {
		t.Fatalf("a dead socket stopped the server: %v", err)
	}
	if conn, err := net.Dial("unix", path); err != nil {
		t.Fatal(err)
	} else {
		_ = conn.Close()
	}
}

// Catches a closing server unlinking the socket its successor already serves on.
func TestCloseLeavesASuccessorsSocket(t *testing.T) {
	p, _ := served(t)
	path := filepath.Join(privateDir(t), "client.grpc")
	if err := p.ServeUnix(path); err != nil {
		t.Fatal(err)
	}
	if err := os.Remove(path); err != nil {
		t.Fatal(err)
	}
	successor, err := net.Listen("unix", path)
	if err != nil {
		t.Fatal(err)
	}
	defer successor.Close()
	p.Close()
	conn, err := net.Dial("unix", path)
	if err != nil {
		t.Fatalf("the successor lost its socket: %v", err)
	}
	_ = conn.Close()
}
