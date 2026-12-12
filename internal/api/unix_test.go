package api

import (
	"context"
	"errors"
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
