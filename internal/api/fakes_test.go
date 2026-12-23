package api

import (
	"context"
	"os"
	"sync/atomic"
	"testing"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/vault"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
)

// fakeOllama has no model and holds a pull open until its context ends.
type fakeOllama struct {
	probes atomic.Int32
	pulled chan struct{}
	ended  chan struct{}
}

func newFakeOllama() *fakeOllama {
	return &fakeOllama{pulled: make(chan struct{}, 1), ended: make(chan struct{}, 1)}
}

func (f *fakeOllama) Model(context.Context) (vault.Model, error) {
	f.probes.Add(1)
	return vault.Model{}, vault.ErrModelMissing
}

func (f *fakeOllama) Pull(ctx context.Context, _ func(vault.PullProgress)) error {
	f.pulled <- struct{}{}
	<-ctx.Done()
	f.ended <- struct{}{}
	return ctx.Err()
}

// serve starts a core over ollama on a socket of its own and serves it, closing
// both when the test ends.
func serve(t *testing.T, ollama core.OllamaClient) *InProcess {
	t.Helper()
	hub := NewHub()
	return serveHub(t, ollama, hub, hub)
}

// serveHub serves hub over a core that publishes its own events to events.
func serveHub(t *testing.T, ollama core.OllamaClient, events core.Events, hub *Hub) *InProcess {
	t.Helper()
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Remove(socket) })
	root := t.TempDir()
	remote := NewRemote(hub)
	p, err := Serve(core.New(core.Options{Root: root, Config: &config.Config{Root: root}, Ollama: ollama}, remote, events), remote, socket, "test-build")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(p.Close)
	return p
}

// hello identifies a client on p and returns a connection carrying its id.
func hello(t *testing.T, p *InProcess) grpc.ClientConnInterface {
	t.Helper()
	resp, err := qroutonv1.NewWorkbenchServiceClient(p.Conn).Hello(context.Background(), &qroutonv1.HelloRequest{Protocol: ProtocolVersion, ClientName: "test"})
	if err != nil {
		t.Fatal(err)
	}
	return Identified(p.Conn, resp.GetClientId())
}

// clientOf is the id conn sends with every call.
func clientOf(t *testing.T, conn grpc.ClientConnInterface) string {
	t.Helper()
	return conn.(identified).id()
}
