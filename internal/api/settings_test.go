package api

import (
	"errors"
	"testing"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
	"google.golang.org/protobuf/proto"
)

func TestSettingsClientsPreserveZoomRejectConflictsAndAcceptLegacySaves(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	if err := config.Save(&config.Config{Root: t.TempDir()}); err != nil {
		t.Fatal(err)
	}
	server := serve(t, newFakeOllama())
	ctx := t.Context()
	client := func(name string) qroutonv1.SettingsServiceClient {
		id, err := qroutonv1.NewWorkbenchServiceClient(server.Conn).Hello(ctx, &qroutonv1.HelloRequest{Protocol: ProtocolVersion, ClientName: name})
		if err != nil {
			t.Fatal(err)
		}
		return qroutonv1.NewSettingsServiceClient(Identified(server.Conn, id.ClientId))
	}
	a, b := client("another"), client("qrouton-window")
	load := func(c qroutonv1.SettingsServiceClient) *qroutonv1.SettingsInput {
		v, err := c.Load(ctx, &qroutonv1.SettingsServiceLoadRequest{})
		if err != nil || !v.GetView().GetSupportsBaseline() {
			t.Fatalf("load %v: %v", v, err)
		}
		x := v.View
		return &qroutonv1.SettingsInput{Root: x.Root, Orgs: x.Orgs, Editor: x.Editor, Chime: x.Chime, UiScale: x.UiScale, Stickers: x.Stickers, Thoughts: &qroutonv1.ThoughtsInput{}}
	}
	save := func(c qroutonv1.SettingsServiceClient, in, base *qroutonv1.SettingsInput) error {
		_, err := c.Save(ctx, &qroutonv1.SettingsServiceSaveRequest{Input: in, Baseline: base})
		return err
	}
	left, right := load(a), load(b)
	if _, err := a.AdjustUIScale(ctx, &qroutonv1.SettingsServiceAdjustUIScaleRequest{Action: "in"}); err != nil {
		t.Fatal(err)
	}
	draft := proto.CloneOf(left)
	draft.Editor = "zed"
	if err := save(a, draft, left); err != nil {
		t.Fatal(err)
	}
	draft = proto.CloneOf(right)
	draft.Chime = false
	if err := save(b, draft, right); err != nil {
		t.Fatal(err)
	}
	draft.Editor = "code"
	if err := save(b, draft, right); status.Code(err) != codes.Aborted || !errors.Is(FromStatus(err), core.ErrSettingsChanged) {
		t.Fatalf("conflicting save = %v", err)
	}
	if got := load(a); got.UiScale != 110 || got.Editor != "zed" || got.Chime {
		t.Fatalf("merged = %v", got)
	}
	if err := save(b, draft, nil); err != nil || load(a).Editor != "code" {
		t.Fatalf("legacy save = %v", err)
	}
}
