// Command startagent has the running daemon start an agent, as a window over SSH
// would, so that a check can see what the agent was given. Its argument is the
// session's folder, which it makes.
package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
)

const limit = 40 * time.Second

func main() {
	ctx, cancel := context.WithTimeout(context.Background(), limit)
	defer cancel()
	if err := start(ctx, os.Args[len(os.Args)-1]); err != nil {
		fmt.Fprintln(os.Stderr, "startagent:", err)
		os.Exit(1)
	}
}

func start(ctx context.Context, dir string) error {
	slug := filepath.Base(dir)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	if err := session.WriteManifest(dir, session.Manifest{Slug: slug, Mode: session.ModeAssistant, Runner: "codex"}); err != nil {
		return err
	}
	daemon, err := workbench.Look()
	if err != nil {
		return err
	}
	if daemon.GRPC == "" {
		return errors.New("no daemon is running")
	}
	raw, err := api.DialUnix(daemon.GRPC)
	if err != nil {
		return err
	}
	defer raw.Close()
	hello, err := qroutonv1.NewWorkbenchServiceClient(raw).Hello(ctx, &qroutonv1.HelloRequest{
		Protocol: api.ProtocolVersion, Capabilities: []string{string(core.CapabilityWindow)}})
	if err != nil {
		return err
	}
	conn := api.Identified(raw, hello.GetClientId())
	events := qroutonv1.NewEventServiceClient(conn)
	stream, err := events.Subscribe(ctx, &qroutonv1.SubscribeRequest{Session: new(string)})
	if err != nil {
		return err
	}
	if _, err := stream.Header(); err != nil {
		return err
	}
	if _, err := qroutonv1.NewSessionServiceClient(conn).Show(ctx, &qroutonv1.SessionServiceShowRequest{Slug: slug}); err != nil {
		return err
	}
	snapshot, err := events.Snapshot(ctx, &qroutonv1.EventServiceSnapshotRequest{})
	if err != nil {
		return err
	}
	// The agent's terminal starts once someone gives it a size.
	terminals, id := qroutonv1.NewTerminalServiceClient(conn), snapshot.GetChrome().GetTerminal()
	attached, err := terminals.Attach(ctx, &qroutonv1.AttachRequest{TerminalId: id})
	if err != nil {
		return err
	}
	_, err = terminals.AcquireControl(ctx, &qroutonv1.AcquireControlRequest{TerminalId: id, Lifetime: attached.GetLifetime(),
		Size: &qroutonv1.TerminalSize{Cols: 80, Rows: 24}})
	return err
}
