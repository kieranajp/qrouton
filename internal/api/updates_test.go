package api

import (
	"context"
	"io"
	"net/http"
	"os"
	"strings"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/protobuf/proto"
)

type gitHub chan string

func (g gitHub) RoundTrip(req *http.Request) (*http.Response, error) {
	g <- req.URL.Path
	return &http.Response{StatusCode: http.StatusOK, Header: http.Header{},
		Body: io.NopCloser(strings.NewReader(`{"tag_name":"v1.8.0","html_url":"https://example.com/v1.8.0"}`))}, nil
}

// A window that advertises updates starts the check, hears of the release and
// can read it. Any other window, as Wails is, starts nothing.
func TestUpdatesReachOnlyAWindowThatAsksForThem(t *testing.T) {
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.Remove(socket) })
	asked := make(gitHub, 4)
	root := t.TempDir()
	p, err := Start(core.Options{Root: root, Config: &config.Config{Root: root}, Version: "1.7.0",
		GitHubClient: &http.Client{Transport: asked}}, socket, "1.7.0")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(p.Close)

	attach(t, p, core.CapabilityWindow)
	select {
	case path := <-asked:
		t.Fatalf("a window that shows no updates asked for %s", path)
	case <-time.After(200 * time.Millisecond):
	}

	resp, err := qroutonv1.NewWorkbenchServiceClient(p.Conn).Hello(context.Background(), &qroutonv1.HelloRequest{
		Protocol: ProtocolVersion, ClientName: "test", Capabilities: []string{string(core.CapabilityUpdates)}})
	if err != nil {
		t.Fatal(err)
	}
	conn := Identified(p.Conn, resp.GetClientId())
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
	defer cancel()
	stream, err := qroutonv1.NewEventServiceClient(conn).Subscribe(ctx, &qroutonv1.SubscribeRequest{})
	if err != nil {
		t.Fatal(err)
	}
	var told *qroutonv1.UpdateState
	for told == nil {
		next, err := stream.Recv()
		if err != nil {
			t.Fatal(err)
		}
		told = next.GetEvent().GetUpdate()
	}
	read, err := qroutonv1.NewUpdateServiceClient(conn).State(ctx, &qroutonv1.UpdateServiceStateRequest{})
	if err != nil {
		t.Fatal(err)
	}
	for name, state := range map[string]*qroutonv1.UpdateState{"event": told, "read": read.GetState()} {
		if state.GetRunning() != "1.7.0" || state.GetRelease().GetVersion() != "1.8.0" || state.GetRelease().GetUrl() != "https://example.com/v1.8.0" {
			t.Errorf("%s = %v", name, state)
		}
	}
}

// Catches a panel told of the wrong session, or of a number in another's place.
func TestRunningTellsAWindowWhatARestartWouldStop(t *testing.T) {
	service := &updateService{running: func() []core.RunningSession {
		return []core.RunningSession{{Slug: "octopus", Agents: 4, Working: 3, State: "working", Shells: 2, Commands: []string{"go test"}}}
	}}
	reply, err := service.Running(context.Background(), &qroutonv1.UpdateServiceRunningRequest{})
	want := &qroutonv1.RunningSession{Slug: "octopus", Agents: 4, Working: 3, State: "working", Shells: 2, Commands: []string{"go test"}}
	if err != nil || len(reply.GetSessions()) != 1 || !proto.Equal(reply.GetSessions()[0], want) {
		t.Fatalf("running = %v, %v", reply, err)
	}
}
