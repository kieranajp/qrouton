package desktop

import (
	"context"
	"log"
	"sync/atomic"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
)

// server starts the core on socket and serves it in this process.
type server func(socket, build string) (*api.InProcess, error)

// inProcess is the core served in this process, the clients the adapters call
// it through once Hello has named this client, and the translator that carries
// its events to the pages.
type inProcess struct {
	*api.InProcess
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

	stop       context.CancelFunc
	translated chan struct{}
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

// startInProcess serves the core, says Hello with what local can answer, and
// answers the core's calls with local from then on.
func startInProcess(serve server, socket, version string, emit emitter, local core.Client) (*inProcess, error) {
	served, err := serve(socket, api.Build(version))
	if err != nil {
		return nil, err
	}
	reg := &registration{workbench: qroutonv1.NewWorkbenchServiceClient(served.Conn), request: &qroutonv1.HelloRequest{
		Protocol:     api.ProtocolVersion,
		Build:        api.Build(version),
		ClientName:   applicationName,
		Capabilities: advertised(local),
	}}
	if _, err := reg.hello(context.Background()); err != nil {
		served.Close()
		return nil, api.FromStatus(err)
	}
	conn := api.IdentifiedBy(served.Conn, reg.id)
	ctx, stop := context.WithCancel(context.Background())
	terminals := newTerminals(qroutonv1.NewTerminalServiceClient(conn))
	windows := qroutonv1.NewWindowServiceClient(conn)
	chrome := &Chrome{chrome: qroutonv1.NewChromeServiceClient(conn)}
	events := &translator{
		reg:          reg,
		chrome:       chrome,
		events:       qroutonv1.NewEventServiceClient(conn),
		windows:      windows,
		terminals:    terminals,
		emit:         emit,
		capabilities: &answerer{ctx: ctx, local: local, answers: qroutonv1.NewCapabilityServiceClient(conn)},
	}
	stream, err := events.subscribe(ctx)
	if err != nil {
		stop()
		served.Close()
		return nil, api.FromStatus(err)
	}
	in := &inProcess{
		InProcess:  served,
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
		stop:       stop,
		translated: make(chan struct{}),
	}
	go func() {
		defer close(in.translated)
		events.run(ctx, stream)
	}()
	return in, nil
}

// Close ends the translator before the server and the core go, so it never
// resubscribes to a server that is stopping.
func (in *inProcess) Close() {
	in.stop()
	<-in.translated
	in.InProcess.Close()
}

// serveBrowser opens the session start endpoint when config lists an origin. A
// failure leaves the workbench running without it.
func (in *inProcess) serveBrowser(cfg *config.Config, serve func(*config.Config, int) error) {
	snapshot := cfg.Snapshot()
	if snapshot == nil || !snapshot.BrowserStart.Enabled() {
		return
	}
	if serve == nil {
		serve = in.ServeBrowser
	}
	if err := serve(cfg, snapshot.BrowserStart.EffectivePort()); err != nil {
		log.Printf(browserStartLogFormat, err)
	}
}

// terminalSession names the session a terminal belongs to, or "" when none does.
func (in *inProcess) terminalSession(terminal string) string {
	resp, err := in.terminals.Session(context.Background(), &qroutonv1.SessionRequest{TerminalId: terminal})
	if err != nil {
		return ""
	}
	return resp.GetSlug()
}
