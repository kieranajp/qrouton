package desktop

import (
	"context"
	"sync"
	"sync/atomic"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
)

// workbenchClient holds the named client's adapters and event translator.
type workbenchClient struct {
	Conn       *grpc.ClientConn
	disconnect func()
	workbench  qroutonv1.WorkbenchServiceClient
	ollama     qroutonv1.OllamaServiceClient
	terminals  *terminals
	sessions   qroutonv1.SessionServiceClient
	windows    qroutonv1.WindowServiceClient
	assets     qroutonv1.AssetServiceClient
	bugReports qroutonv1.BugReportServiceClient
	chrome     *Chrome
	dashboard  qroutonv1.DashboardServiceClient
	repos      qroutonv1.RepositoryServiceClient
	assembly   qroutonv1.AssemblyServiceClient
	picker     qroutonv1.PickerServiceClient
	settings   qroutonv1.SettingsServiceClient
	profiles   qroutonv1.ProfileServiceClient
	firstRun   qroutonv1.FirstRunServiceClient
	placement  qroutonv1.PlacementServiceClient
}

// One handshake renews the id for all adapters after a long disconnect.
type registration struct {
	workbench qroutonv1.WorkbenchServiceClient
	request   *qroutonv1.HelloRequest
	current   atomic.Pointer[qroutonv1.HelloResponse]
}

func (r *registration) id() string { return r.current.Load().GetClientId() }

func (r *registration) hello(ctx context.Context) (changed bool, err error) {
	next, err := r.workbench.Hello(ctx, r.request)
	if err != nil {
		return false, err
	}
	prev := r.current.Swap(next)
	return prev != nil && next.GetInstanceId() != prev.GetInstanceId(), nil
}

func dialDaemon(link *daemonLink, version string, emit emitter, local core.Client) (*workbenchClient, error) {
	conn, err := api.DialUnixAt(func() string { return workbench.GRPCPath(link.path()) })
	if err != nil {
		return nil, err
	}
	link.redial = conn.ResetConnectBackoff
	return attachClient(conn, func() { _ = conn.Close() }, version, emit, local, link)
}

func attachClient(raw *grpc.ClientConn, closeConn func(), version string, emit emitter, local core.Client, link *daemonLink) (*workbenchClient, error) {
	reg := &registration{workbench: qroutonv1.NewWorkbenchServiceClient(raw), request: &qroutonv1.HelloRequest{
		Protocol:     api.ProtocolVersion,
		Build:        api.Build(version),
		ClientName:   applicationName,
		Capabilities: advertised(local),
	}}
	hello, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	if _, err := reg.hello(hello); err != nil {
		closeConn()
		return nil, api.FromStatus(err)
	}
	conn := api.IdentifiedBy(raw, reg.id)
	ctx, stop := context.WithCancel(context.Background())
	terminals := newTerminals(qroutonv1.NewTerminalServiceClient(conn))
	windows := qroutonv1.NewWindowServiceClient(conn)
	chrome := &Chrome{chrome: qroutonv1.NewChromeServiceClient(conn)}
	events := &translator{
		link:         link,
		reg:          reg,
		chrome:       chrome,
		events:       qroutonv1.NewEventServiceClient(conn),
		windows:      windows,
		terminals:    terminals,
		emit:         emit,
		capabilities: &answerer{ctx: ctx, local: local, answers: qroutonv1.NewCapabilityServiceClient(conn)},
	}
	if link != nil {
		events.capabilities.alert = link.alert
	}
	stream, err := events.subscribe(ctx)
	if err != nil {
		stop()
		closeConn()
		return nil, api.FromStatus(err)
	}
	in := &workbenchClient{
		Conn:       raw,
		workbench:  qroutonv1.NewWorkbenchServiceClient(conn),
		ollama:     qroutonv1.NewOllamaServiceClient(conn),
		terminals:  terminals,
		sessions:   qroutonv1.NewSessionServiceClient(conn),
		windows:    windows,
		assets:     qroutonv1.NewAssetServiceClient(conn),
		bugReports: qroutonv1.NewBugReportServiceClient(conn),
		chrome:     chrome,
		dashboard:  qroutonv1.NewDashboardServiceClient(conn),
		repos:      qroutonv1.NewRepositoryServiceClient(conn),
		assembly:   qroutonv1.NewAssemblyServiceClient(conn),
		picker:     qroutonv1.NewPickerServiceClient(conn),
		settings:   qroutonv1.NewSettingsServiceClient(conn),
		profiles:   qroutonv1.NewProfileServiceClient(conn),
		firstRun:   qroutonv1.NewFirstRunServiceClient(conn),
		placement:  qroutonv1.NewPlacementServiceClient(conn),
	}
	translated := make(chan struct{})
	in.disconnect = sync.OnceFunc(func() {
		terminals.detachAll()
		events.stopFollowing()
		stop()
		<-translated
		closeConn()
	})
	go func() {
		defer close(translated)
		events.run(ctx, stream)
	}()
	return in, nil
}

// Close ends the translator before closing this client's connection.
func (in *workbenchClient) Close() {
	in.disconnect()
}

// terminalSession names the session a terminal belongs to, or "" when none does.
func (in *workbenchClient) terminalSession(terminal string) string {
	resp, err := in.terminals.Session(context.Background(), &qroutonv1.SessionRequest{TerminalId: terminal})
	if err != nil {
		return ""
	}
	return resp.GetSlug()
}
