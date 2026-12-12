package main

import (
	"context"
	"log"
	"os"
	"os/signal"
	"syscall"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/vault"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// daemonWindows checks compatibility before forwarding a ticket or launching
// a desktop. A failed Hello must never lead to a replacement daemon.
func daemonWindows(path string) (uint32, error) {
	conn, err := api.DialUnix(path)
	if err != nil {
		return 0, err
	}
	defer conn.Close()
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	reply, err := qroutonv1.NewWorkbenchServiceClient(conn).Hello(ctx, &qroutonv1.HelloRequest{
		Protocol: api.ProtocolVersion, Build: api.Build(version), ClientName: appName,
	})
	return reply.GetWindowCount(), api.FromStatus(err)
}

func (p workbenchPorts) daemon() error {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	replaced := make(chan struct{})
	opts := core.Options{
		Root: p.cfg.Root, Config: p.cfg, Launcher: p, Scoped: p.spec.Scoped,
		ValidateEditor: p.ValidateEditor, ValidateLaunch: p.ValidateLaunch,
		LinearCommand:     []string{p.bin, "--" + linearIssueFlag},
		LinearEnvironment: []string{linearPromptEnvVar},
		Vault:             core.OpenVault(p.cfg), Ollama: vault.NewOllama(),
		ReplaceHost: func(pending func() (string, string)) error {
			if err := p.replaceHost(pending); err != nil {
				return err
			}
			close(replaced)
			return nil
		},
	}
	defer workbench.Unpublish(p.spec.Socket)
	return serveDaemon(ctx, opts, p.spec, replaced, workbench.Publish)
}

func serveDaemon(ctx context.Context, opts core.Options, spec launch.WorkbenchSpec, replaced <-chan struct{}, publish func(string) error) error {
	host, err := api.Start(opts, spec.Socket, api.Build(version))
	if err != nil {
		return err
	}
	defer host.Close()
	path := workbench.GRPCPath(spec.Socket)
	if err := host.ServeUnix(path); err != nil {
		return err
	}
	if _, err := daemonWindows(path); err != nil {
		return err
	}
	if spec.Ticket != "" {
		if _, err := workbench.OpenTicket(ctx, spec.Socket, spec.Ticket, spec.TicketPrompt); err != nil {
			return err
		}
	}
	serveBrowser(opts.Config, host.ServeBrowser)
	if err := publish(spec.Socket); err != nil {
		return err
	}
	select {
	case <-ctx.Done():
	case <-replaced:
		host.Drain()
	}
	return nil
}

// replaceHost runs only with session admission closed and no work running.
// The old descriptor remains discoverable if the successor fails to start.
func (p workbenchPorts) replaceHost(pending func() (string, string)) error {
	return workbench.WithLaunchLock(func() error {
		if !workbench.Published(p.spec.Socket) {
			return workbench.ErrWorkbenchUnreachable
		}
		windows, err := daemonWindows(workbench.GRPCPath(p.spec.Socket))
		if err != nil {
			return err
		}
		if windows > 1 {
			return core.ErrHostBusy
		}
		socket, err := workbench.NewSocketPath()
		if err != nil {
			return err
		}
		next := p.spec
		next.Socket = socket
		next.Ticket, next.TicketPrompt = pending()
		return launch.Detach(launch.WorkbenchArgv(p.bin, next), config.WithoutOverrides(p.env), socket, workbenchLog(next))
	})
}

func serveBrowser(cfg *config.Config, serve func(*config.Config, int) error) {
	if snapshot := cfg.Snapshot(); snapshot != nil && snapshot.BrowserStart.Enabled() {
		if err := serve(cfg, snapshot.BrowserStart.EffectivePort()); err != nil {
			log.Printf(browserStartLogFormat, err)
		}
	}
}
