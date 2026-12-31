// Package api serves the core as gRPC services.
package api

import (
	"context"
	"errors"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"sync"
	"syscall"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"google.golang.org/grpc"
	"google.golang.org/grpc/backoff"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/keepalive"
	"google.golang.org/grpc/test/bufconn"
)

const (
	maxMessage = 32 << 20
	bufferSize = 1 << 20
	rpcTarget  = "passthrough:///qrouton"
)

// silence drops a client that is frozen or cut off. Its terminals then free
// up after the usual grace. gRPC answers these pings itself.
var silence = keepalive.ServerParameters{Time: 20 * time.Second, Timeout: 15 * time.Second}

// localConnect suits a socket on this machine.
var localConnect = grpc.ConnectParams{
	Backoff:           backoff.Config{BaseDelay: 50 * time.Millisecond, Multiplier: 1.6, Jitter: 0.2, MaxDelay: time.Second},
	MinConnectTimeout: 5 * time.Second,
}

// InProcess is the core served on an in-memory listener and a connection to it.
type InProcess struct {
	Conn *grpc.ClientConn

	core   *core.Core
	remote *Remote
	server *grpc.Server
	served sync.WaitGroup
	writes *sync.WaitGroup
	unix   []unixSocket
	once   sync.Once

	mu          sync.Mutex
	closed      bool
	browser     *http.Server
	browserAddr net.Addr
	browserDone chan struct{}
	// browserRetry stops the wait for a taken port; browserRetried closes when
	// that wait has ended.
	browserRetry   context.CancelFunc
	browserRetried chan struct{}
	// browserGrace bounds how long Close waits for a request in flight, since a
	// client that stops reading can stall its response forever.
	browserGrace time.Duration
}

// Start builds a core whose client is whoever attaches, starts it on the
// process socket and serves it.
func Start(opts core.Options, socket, build string) (*InProcess, error) {
	hub := NewHub()
	remote := NewRemote(hub)
	return Serve(core.New(opts, remote, hub), remote, socket, build)
}

// Serve starts kernel on the process socket and serves it to the clients
// remote reaches, streaming the events of remote's hub. A core that fails to
// start is shut down before Serve returns.
func Serve(kernel *core.Core, remote *Remote, socket, build string) (*InProcess, error) {
	if err := kernel.Start(socket); err != nil {
		kernel.Shutdown()
		return nil, err
	}
	listener := bufconn.Listen(bufferSize)
	hub, ids := remote.hub, &remote.hub.clients
	hub.adopted = func() { kernel.Sessions.Follow(hub.followed) }
	server := grpc.NewServer(
		grpc.WaitForHandlers(true),
		grpc.MaxRecvMsgSize(maxMessage),
		grpc.MaxSendMsgSize(maxMessage),
		grpc.KeepaliveParams(silence),
		grpc.ChainUnaryInterceptor(ids.unary, validReplies),
		grpc.StreamInterceptor(ids.stream),
	)
	qroutonv1.RegisterWorkbenchServiceServer(server, &workbenchService{hub: hub, build: build, clients: ids, core: kernel})
	qroutonv1.RegisterEventServiceServer(server, &eventService{hub: hub, core: kernel})
	qroutonv1.RegisterCapabilityServiceServer(server, &capabilityService{remote: remote})
	terminals := &terminalService{core: kernel, hub: hub}
	qroutonv1.RegisterTerminalServiceServer(server, terminals)
	qroutonv1.RegisterWindowServiceServer(server, &windowService{hub: hub, windows: kernel.Windows, terminals: terminals})
	qroutonv1.RegisterAssetServiceServer(server, &assetService{windows: kernel.Windows})
	qroutonv1.RegisterSessionServiceServer(server, &sessionService{remote: remote, sessions: kernel.Sessions, assembly: kernel.Assembly})
	qroutonv1.RegisterBugReportServiceServer(server, &bugReportService{reports: kernel.BugReports})
	qroutonv1.RegisterChromeServiceServer(server, &chromeService{hub: hub, chrome: kernel.Chrome})
	qroutonv1.RegisterDashboardServiceServer(server, &dashboardService{dashboard: kernel.Dashboard})
	qroutonv1.RegisterAssemblyServiceServer(server, &assemblyService{hub: hub, assembly: kernel.Assembly})
	qroutonv1.RegisterRepositoryServiceServer(server, &repositoryService{repos: kernel.Repositories, orgs: kernel.Orgs})
	qroutonv1.RegisterPickerServiceServer(server, &pickerService{hub: hub, picker: kernel.Picker})
	qroutonv1.RegisterSettingsServiceServer(server, &settingsService{remote: remote, settings: kernel.Settings})
	qroutonv1.RegisterFirstRunServiceServer(server, &firstRunService{firstRun: kernel.FirstRun})
	qroutonv1.RegisterPlacementServiceServer(server, &placementService{placement: kernel.Placement})
	qroutonv1.RegisterProfileServiceServer(server, &profileService{hub: hub, profiles: kernel.Profiles})
	qroutonv1.RegisterUpdateServiceServer(server, &updateService{updates: kernel.Updates, running: kernel.Running})
	if kernel.Ollama != nil {
		qroutonv1.RegisterOllamaServiceServer(server, &ollamaService{ollama: kernel.Ollama})
	}
	p := &InProcess{core: kernel, remote: remote, server: server, writes: &terminals.writes, browserGrace: browserShutdownGrace}
	p.serve(listener)
	conn, err := Dial(listener.DialContext, localConnect)
	if err != nil {
		p.Close()
		return nil, err
	}
	p.Conn = conn
	return p, nil
}

func (p *InProcess) serve(listener net.Listener) {
	p.served.Go(func() { _ = p.server.Serve(listener) })
}

// ServeUnix exposes the same workbench to clients in other processes.
func (p *InProcess) ServeUnix(path string) error {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.closed {
		return core.ErrShuttingDown
	}
	if err := privateSocket(path); err != nil {
		return err
	}
	listener, err := listenUnix(path)
	if err != nil {
		return err
	}
	if err := os.Chmod(path, 0o600); err != nil {
		listener.Close()
		return err
	}
	info, err := os.Lstat(path)
	if err != nil {
		listener.Close()
		return err
	}
	// A successor may own the path by the time this listener closes.
	listener.SetUnlinkOnClose(false)
	p.unix = append(p.unix, unixSocket{path: path, info: info})
	p.serve(listener)
	return nil
}

type unixSocket struct {
	path string
	info os.FileInfo
}

// remove runs while the listener is open, which keeps the file's identity its own.
func (u unixSocket) remove() {
	if info, err := os.Lstat(u.path); err == nil && os.SameFile(info, u.info) {
		_ = os.Remove(u.path)
	}
}

// listenUnix takes over a socket file only when the process behind it has gone.
func listenUnix(path string) (*net.UnixListener, error) {
	addr := &net.UnixAddr{Name: path, Net: "unix"}
	listener, err := net.ListenUnix("unix", addr)
	if !errors.Is(err, syscall.EADDRINUSE) {
		return listener, err
	}
	conn, dialled := net.DialUnix("unix", nil, addr)
	if dialled == nil {
		_ = conn.Close()
		return nil, err
	}
	if info, statErr := os.Lstat(path); statErr != nil || info.Mode().Type() != os.ModeSocket || !errors.Is(dialled, syscall.ECONNREFUSED) {
		return nil, err
	}
	if err := os.Remove(path); err != nil {
		return nil, err
	}
	return net.ListenUnix("unix", addr)
}

func privateSocket(path string) error {
	dir, err := os.Lstat(filepath.Dir(path))
	if err != nil {
		return err
	}
	if !filepath.IsAbs(path) || !dir.IsDir() || dir.Mode().Perm()&0o077 != 0 || dir.Sys().(*syscall.Stat_t).Uid != uint32(os.Getuid()) {
		return ErrSocketDirectory
	}
	return nil
}

// DialUnix opens a client connection. Hello checks readiness and compatibility.
func DialUnix(path string) (*grpc.ClientConn, error) {
	if err := privateSocket(path); err != nil {
		return nil, err
	}
	return DialUnixAt(func() string { return path })
}

// DialUnixAt reads the path each time it connects, so one connection can
// follow the workbench to another server.
func DialUnixAt(path func() string) (*grpc.ClientConn, error) {
	return Dial(func(ctx context.Context) (net.Conn, error) {
		at := path()
		if err := privateSocket(at); err != nil {
			return nil, err
		}
		return (&net.Dialer{}).DialContext(ctx, "unix", at)
	}, localConnect)
}

// Dial opens a client connection over whatever connect returns, each time it connects.
func Dial(connect func(context.Context) (net.Conn, error), params grpc.ConnectParams) (*grpc.ClientConn, error) {
	return grpc.NewClient(rpcTarget,
		grpc.WithContextDialer(func(ctx context.Context, _ string) (net.Conn, error) { return connect(ctx) }),
		grpc.WithTransportCredentials(insecure.NewCredentials()),
		grpc.WithConnectParams(params),
		grpc.WithDefaultCallOptions(grpc.MaxCallRecvMsgSize(maxMessage), grpc.MaxCallSendMsgSize(maxMessage)),
	)
}

// Close stops serving before it stops the core, so no call lands on a core
// that has gone. It fails the calls waiting on a client and cancels session
// starts first: both servers wait for every request, and a start mid-clone
// would hold them for the whole clone. Only the first call does anything.
func (p *InProcess) Close() { p.close(false, core.ErrShuttingDown) }

// Drain lets the settings RPC that requested a handover send its reply.
// A client that keeps a stream open cannot hold the retired daemon forever.
func (p *InProcess) Drain() { p.close(true, core.ErrShuttingDown) }

// Stop is Close for a user who asked, which it tells every client first. It
// drains so that they hear it before the connection goes.
func (p *InProcess) Stop() { p.close(true, ErrWorkbenchStopped) }

func (p *InProcess) close(drain bool, reason error) {
	p.once.Do(func() {
		p.remote.close(reason)
		p.core.CancelStarts()
		p.closeBrowser()
		if p.Conn != nil {
			_ = p.Conn.Close()
		}
		p.mu.Lock()
		for _, socket := range p.unix {
			socket.remove()
		}
		p.mu.Unlock()
		if drain {
			stop := time.AfterFunc(3*time.Second, p.server.Stop)
			p.server.GracefulStop()
			stop.Stop()
		} else {
			p.server.Stop()
		}
		p.served.Wait()
		p.remote.hub.adopting.Wait()
		p.core.Shutdown()
		p.writes.Wait()
	})
}
