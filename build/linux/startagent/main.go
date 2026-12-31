// Command startagent drives the running daemon as a window would, for the checks
// in build/linux.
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
	"google.golang.org/grpc"
)

const (
	limit = 40 * time.Second
	usage = `usage: startagent DIR           make a session in DIR and start its agent
       startagent show SLUG     start a saved session's agent
       startagent seed REPO SHA write settings, an account and a session on the listed REPO, and print its slug
       startagent read          print what seed wrote
       startagent offer TICKET  offer a ticket and print what became of it`
)

func main() {
	ctx, cancel := context.WithTimeout(context.Background(), limit)
	defer cancel()
	if err := run(ctx, os.Args[1:]); err != nil {
		fmt.Fprintln(os.Stderr, "startagent:", err)
		os.Exit(1)
	}
}

func run(ctx context.Context, args []string) error {
	switch {
	case len(args) == 1 && args[0] == "read":
		return read(ctx)
	case len(args) == 1:
		return start(ctx, args[0])
	case len(args) == 2 && args[0] == "offer":
		return offer(args[1])
	case len(args) == 2 && args[0] == "show":
		return show(ctx, args[1])
	case len(args) == 3 && args[0] == "seed":
		return seed(ctx, args[1], args[2])
	}
	return errors.New(usage)
}

func start(ctx context.Context, dir string) error {
	slug := filepath.Base(dir)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return err
	}
	if err := session.WriteManifest(dir, session.Manifest{Slug: slug, Mode: session.ModeAssistant, Runner: "codex"}); err != nil {
		return err
	}
	return show(ctx, slug)
}

func connect(ctx context.Context, capabilities ...string) (grpc.ClientConnInterface, error) {
	daemon, err := workbench.Look()
	if err != nil {
		return nil, err
	}
	if daemon.GRPC == "" {
		return nil, errors.New("no daemon is running")
	}
	raw, err := api.DialUnix(daemon.GRPC)
	if err != nil {
		return nil, err
	}
	hello, err := qroutonv1.NewWorkbenchServiceClient(raw).Hello(ctx, &qroutonv1.HelloRequest{
		Protocol: api.ProtocolVersion, Capabilities: capabilities})
	if err != nil {
		return nil, err
	}
	return api.Identified(raw, hello.GetClientId()), nil
}

// dashboard opens the event stream on no session, as a window does, and answers what it shows.
func dashboard(ctx context.Context, conn grpc.ClientConnInterface) (*qroutonv1.EventServiceSnapshotResponse, error) {
	events := qroutonv1.NewEventServiceClient(conn)
	stream, err := events.Subscribe(ctx, &qroutonv1.SubscribeRequest{Session: new(string)})
	if err != nil {
		return nil, err
	}
	if _, err := stream.Header(); err != nil {
		return nil, err
	}
	return events.Snapshot(ctx, &qroutonv1.EventServiceSnapshotRequest{})
}

func offer(ticket string) error {
	daemon, err := workbench.Look()
	if err != nil {
		return err
	}
	outcome, err := workbench.OpenTicket(context.Background(), daemon.Socket, ticket, "")
	fmt.Println(outcome)
	return err
}

func show(ctx context.Context, slug string) error {
	conn, err := connect(ctx, string(core.CapabilityWindow))
	if err != nil {
		return err
	}
	if _, err := dashboard(ctx, conn); err != nil {
		return err
	}
	if _, err := qroutonv1.NewSessionServiceClient(conn).Show(ctx, &qroutonv1.SessionServiceShowRequest{Slug: slug}); err != nil {
		return err
	}
	snapshot, err := qroutonv1.NewEventServiceClient(conn).Snapshot(ctx, &qroutonv1.EventServiceSnapshotRequest{})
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

// seed has the daemon write everything itself, so a later build reads what this one wrote.
func seed(ctx context.Context, repo, commit string) error {
	conn, err := connect(ctx)
	if err != nil {
		return err
	}
	settings := qroutonv1.NewSettingsServiceClient(conn)
	loaded, err := settings.Load(ctx, &qroutonv1.SettingsServiceLoadRequest{})
	if err != nil {
		return err
	}
	view := loaded.GetView()
	orgs := view.GetOrgs()
	if _, err := qroutonv1.NewFirstRunServiceClient(conn).Save(ctx, &qroutonv1.FirstRunServiceSaveRequest{
		Input: &qroutonv1.FirstRunInput{Orgs: orgs, Root: view.GetRoot()}}); err != nil {
		return err
	}
	if _, err := settings.Save(ctx, &qroutonv1.SettingsServiceSaveRequest{Input: &qroutonv1.SettingsInput{
		Orgs: orgs, Root: view.GetRoot(), Editor: view.GetEditor(), Launch: view.GetLaunch(), Stickers: view.GetStickers(),
		Chime: false, UiScale: 110, Thoughts: &qroutonv1.ThoughtsInput{}}}); err != nil {
		return err
	}
	if _, err := qroutonv1.NewProfileServiceClient(conn).Add(ctx, &qroutonv1.ProfileServiceAddRequest{
		Input: &qroutonv1.ProfileInput{Runner: "codex", Label: "Test account"}}); err != nil {
		return err
	}
	started, err := qroutonv1.NewSessionServiceClient(conn).Start(ctx, &qroutonv1.SessionServiceStartRequest{
		Repo: repo, Path: ".", Commit: commit, Prompt: "Wait here", Name: "Saved session"})
	if err != nil {
		return err
	}
	fmt.Println(started.GetSession())
	return nil
}

func read(ctx context.Context) error {
	conn, err := connect(ctx)
	if err != nil {
		return err
	}
	settings, err := qroutonv1.NewSettingsServiceClient(conn).Load(ctx, &qroutonv1.SettingsServiceLoadRequest{})
	if err != nil {
		return err
	}
	view := settings.GetView()
	fmt.Printf("settings: owners %q, root %q, chime %t, scale %d\n", view.GetOrgs(), view.GetRoot(), view.GetChime(), view.GetUiScale())
	profiles, err := qroutonv1.NewProfileServiceClient(conn).View(ctx, &qroutonv1.ProfileServiceViewRequest{})
	if err != nil {
		return err
	}
	for _, runner := range profiles.GetView().GetRunners() {
		for _, p := range runner.GetProfiles() {
			fmt.Printf("account: %s %q %q in %q\n", runner.GetId(), p.GetId(), p.GetLabel(), p.GetDir())
		}
	}
	snapshot, err := dashboard(ctx, conn)
	if err != nil {
		return err
	}
	for _, s := range snapshot.GetChrome().GetSessions() {
		fmt.Printf("session: %s %q", s.GetSlug(), s.GetName())
		for _, repo := range s.GetRepos() {
			fmt.Printf(", %s %s", repo.GetRole(), repo.GetName())
		}
		fmt.Printf(", runner %s\n", s.GetRunner())
	}
	return nil
}
