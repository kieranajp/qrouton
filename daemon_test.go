package main

import (
	"bytes"
	"log"
	"net"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/workbench"
)

func fixtureSocket(t *testing.T) string {
	t.Helper()
	dir, err := os.MkdirTemp("/tmp", "qrd-")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	return filepath.Join(dir, "host.sock")
}

func TestDaemonServesNoBrowserEndpointWithoutOrigins(t *testing.T) {
	serveBrowser(&config.Config{}, func(*config.Config, int) error {
		t.Fatal("browser endpoint served without origins")
		return nil
	})
}

func TestDaemonWaitsForATakenBrowserPortAndServesOnceItFrees(t *testing.T) {
	taken, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer taken.Close()
	logged := &lockedBuffer{}
	log.SetOutput(logged)
	t.Cleanup(func() { log.SetOutput(os.Stderr) })

	root := t.TempDir()
	port := taken.Addr().(*net.TCPAddr).Port
	cfg := &config.Config{Root: root, BrowserStart: config.BrowserStart{
		Origins: []string{"http://localhost:5173"}, Port: port}}
	host, err := api.Start(core.Options{Root: root, Config: cfg, Launcher: workbenchPorts{cfg: cfg}}, fixtureSocket(t), "")
	if err != nil {
		t.Fatal(err)
	}
	defer host.Close()
	serveBrowser(cfg, host.ServeBrowser)
	_ = taken.Close()
	serving := "serving on 127.0.0.1:" + strconv.Itoa(port)
	for deadline := time.Now().Add(5 * time.Second); !strings.Contains(logged.String(), serving); time.Sleep(10 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatalf("the endpoint never came up once its port freed: %q", logged.String())
		}
	}
	var lines []string
	for _, line := range strings.Split(logged.String(), "\n") {
		if strings.Contains(line, "browser start:") {
			lines = append(lines, line)
		}
	}
	if len(lines) != 2 || !strings.Contains(lines[0], "address already in use") || !strings.Contains(lines[1], serving) {
		t.Fatalf("logged %q", lines)
	}
}

// lockedBuffer is a log destination a test can read while loggers still write.
type lockedBuffer struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

func (b *lockedBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Write(p)
}

func (b *lockedBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

func TestLauncherReusesDaemonAndOpensAWindowForAnUnattendedTicket(t *testing.T) {
	socket := fixtureSocket(t)
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true}
	host, err := api.Start(core.Options{Root: cfg.Root, Config: cfg, Launcher: workbenchPorts{cfg: cfg}}, socket, "test")
	if err != nil {
		t.Fatal(err)
	}
	defer host.Close()
	path := workbench.GRPCPath(socket)
	if err := host.ServeUnix(path); err != nil {
		t.Fatal(err)
	}
	previous, discovery := detachProcess, discoverProcess
	defer func() { detachProcess, discoverProcess = previous, discovery }()
	discoverProcess = func() workbench.Discovery { return workbench.Discovery{Socket: socket, GRPC: path} }
	var windows int
	detachProcess = func(spec launch.WorkbenchSpec, _ []string, _ openDetached) error {
		if !slices.Equal(spec.Notices, []string{unknownBuildNotice}) {
			t.Fatalf("the window will say %q of a daemon that takes no launches", spec.Notices)
		}
		if spec.Daemon || spec.Socket != socket || spec.Ticket != "" {
			t.Fatalf("unexpected second daemon or duplicate offer: %+v", spec)
		}
		windows++
		return nil
	}
	if err := open(rootContext(t)); err != nil {
		t.Fatal(err)
	}
	if err := open(rootContext(t, "--linear-issue", "LIF-2841")); err != nil {
		t.Fatal(err)
	}
	if windows != 2 {
		t.Fatalf("launched %d windows", windows)
	}
	hello, err := qroutonv1.NewWorkbenchServiceClient(host.Conn).Hello(t.Context(), &qroutonv1.HelloRequest{Protocol: api.ProtocolVersion, Capabilities: []string{string(core.CapabilityWindow)}})
	if err != nil {
		t.Fatal(err)
	}
	conn := api.Identified(host.Conn, hello.GetClientId())
	stream, err := qroutonv1.NewEventServiceClient(conn).Subscribe(t.Context(), &qroutonv1.SubscribeRequest{})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := stream.Header(); err != nil {
		t.Fatal(err)
	}
	if err := open(rootContext(t, "--linear-issue", "LIF-2841")); err != nil {
		t.Fatal(err)
	}
	if windows != 2 {
		t.Fatal("ticket opened another window despite an attached desktop")
	}
}
