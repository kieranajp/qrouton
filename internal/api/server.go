// Package api serves the core as gRPC services.
package api

import (
	"context"
	"net"
	"net/http"
	"sync"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"google.golang.org/grpc"
	"google.golang.org/grpc/credentials/insecure"
	"google.golang.org/grpc/test/bufconn"
)

const (
	maxMessage     = 32 << 20
	bufferSize     = 1 << 20
	inMemoryTarget = "passthrough:///qrouton"
)

// InProcess is the core served on an in-memory listener and a connection to it.
type InProcess struct {
	Conn *grpc.ClientConn

	core   *core.Core
	remote *Remote
	server *grpc.Server
	served chan struct{}
	writes *sync.WaitGroup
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
	qroutonv1.RegisterPickerServiceServer(server, &pickerService{picker: kernel.Picker})
	qroutonv1.RegisterSettingsServiceServer(server, &settingsService{remote: remote, settings: kernel.Settings})
	qroutonv1.RegisterFirstRunServiceServer(server, &firstRunService{firstRun: kernel.FirstRun})
	qroutonv1.RegisterPlacementServiceServer(server, &placementService{placement: kernel.Placement})
	qroutonv1.RegisterProfileServiceServer(server, &profileService{hub: hub, profiles: kernel.Profiles})
	if kernel.Ollama != nil {
		qroutonv1.RegisterOllamaServiceServer(server, &ollamaService{ollama: kernel.Ollama})
	}
	p := &InProcess{core: kernel, remote: remote, server: server, served: make(chan struct{}), writes: &terminals.writes, browserGrace: browserShutdownGrace}
	go func() {
		defer close(p.served)
		_ = server.Serve(listener)
	}()
	conn, err := grpc.NewClient(inMemoryTarget,
		grpc.WithContextDialer(func(ctx context.Context, _ string) (net.Conn, error) { return listener.DialContext(ctx) }),
		grpc.WithTransportCredentials(insecure.NewCredentials()),
		grpc.WithDefaultCallOptions(grpc.MaxCallRecvMsgSize(maxMessage), grpc.MaxCallSendMsgSize(maxMessage)),
	)
	if err != nil {
		p.Close()
		return nil, err
	}
	p.Conn = conn
	return p, nil
}

// Close stops serving before it stops the core, so no call lands on a core
// that has gone. It fails the calls waiting on a client and cancels session
// starts first: both servers wait for every request, and a start mid-clone
// would hold them for the whole clone. Only the first call does anything.
func (p *InProcess) Close() {
	p.once.Do(func() {
		p.remote.close()
		p.core.CancelStarts()
		p.closeBrowser()
		if p.Conn != nil {
			_ = p.Conn.Close()
		}
		p.server.Stop()
		<-p.served
		p.remote.hub.adopting.Wait()
		p.core.Shutdown()
		p.writes.Wait()
	})
}
