package api

import (
	"context"
	"encoding/json"
	"reflect"
	"testing"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/api/pagejson"
	"github.com/kieranajp/qrouton/internal/api/pagetest"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
	"google.golang.org/protobuf/proto"
)

func filled[T any]() T {
	var v T
	pagetest.FillGo(&v)
	return v
}

// Catches a mapper or schema edit that changes a key or value the page reads
// from a session surface reply, such as a json_name dropped from pickerID or a
// revision protojson would quote.
func TestEveryServiceReplyPageJSONMatchesTheCoreType(t *testing.T) {
	fields, tree, dashboard := filled[status.Fields](), filled[status.AgentTree](), filled[core.DashboardStatus]()
	surfacesOf, doc, diagram := filled[core.Surfaces](), filled[core.Document](), filled[core.RenderedDiagram]()
	selection, preview, report := filled[workbench.AssetSelection](), filled[core.BugReportPreview](), filled[workbench.BugReport]()
	started := filled[core.StartedSession]()
	for _, tc := range []struct {
		name string
		got  json.RawMessage
		want any
	}{
		{"Chrome.Snapshot", pagejson.Marshal(chromeFields(fields)), fields},
		{"Chrome.AgentTree", pagejson.Marshal(agentTree(tree)), tree},
		{"Dashboard.Snapshot", pagejson.Marshal(dashboardStatus(dashboard)), dashboard},
		{"Windows.Surfaces", pagejson.Marshal(surfaces(surfacesOf)), surfacesOf},
		{"Windows.Content", pagejson.Marshal(document(doc)), doc},
		{"Windows.RenderDiagrams", pagejson.List(each([]core.RenderedDiagram{diagram}, renderedDiagram)), []core.RenderedDiagram{diagram}},
		{"Windows.FocusAsset", pagejson.Marshal(assetSelection(selection)), selection},
		{"BugReports.Load", pagejson.Marshal(bugReportPreview(preview)), preview},
		{"BugReports.Confirm", pagejson.Marshal(bugReport(report)), report},
		{"SessionService.GetStarted", pagejson.Marshal(startedSession(started)), started},
	} {
		t.Run(tc.name, func(t *testing.T) {
			want, err := json.Marshal(tc.want)
			if err != nil {
				t.Fatal(err)
			}
			pagetest.Same(t, tc.got, want)
		})
	}
}

// Catches a dashboard mapper that sends a zero time as year one, which the
// page would draw as checked long ago, or no sessions as null.
func TestAnEmptyDashboardReachesThePageWithNullTimesAndNoSessions(t *testing.T) {
	var got map[string]any
	if err := json.Unmarshal(pagejson.Marshal(dashboardStatus(core.DashboardStatus{})), &got); err != nil {
		t.Fatal(err)
	}
	if got["checkedAt"] != nil || got["pausedUntil"] != nil {
		t.Fatalf("an unchecked dashboard has times %v and %v, want null", got["checkedAt"], got["pausedUntil"])
	}
	if sessions, ok := got["sessions"].(map[string]any); !ok || len(sessions) != 0 {
		t.Fatalf("no sessions reached the page as %#v, want {}", got["sessions"])
	}
}

// Catches a viewport report the core reads differently from the one
// encoding/json gave it: a field the schema names otherwise, or an epoch or
// seq lost on the way.
func TestTheViewportReportThePageSendsParsesAsEncodingJSONDid(t *testing.T) {
	for _, sent := range []string{
		`{"epoch":3,"seq":41,"available":true,"selected":true,"intervals":[{"line":1,"to":4},{"line":9,"to":9}]}`,
		`{"epoch":0,"seq":1,"available":false,"selected":false,"intervals":[]}`,
	} {
		var want core.ViewportReport
		if err := json.Unmarshal([]byte(sent), &want); err != nil {
			t.Fatal(err)
		}
		var parsed qroutonv1.ViewportReport
		if err := pagejson.Unmarshal(json.RawMessage(sent), &parsed); err != nil {
			t.Fatal(err)
		}
		if got := viewportReport(&parsed); !reflect.DeepEqual(got, want) {
			t.Fatalf("%s reached the core as %+v, want %+v", sent, got, want)
		}
	}
}

// Catches a repair that writes into the slice the core still holds, which races
// the core and rewrites its own copy.
func TestRepairingAReplyLeavesTheCoresOwnSliceAlone(t *testing.T) {
	tells := []string{"fine", "bad \xff"}
	doc := core.Document{Text: "text \xfe", Tells: tells}
	reply, err := validReplies(context.Background(), nil, &grpc.UnaryServerInfo{}, func(context.Context, any) (any, error) {
		return &qroutonv1.WindowServiceContentResponse{Document: document(doc)}, nil
	})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := proto.Marshal(reply.(proto.Message)); err != nil {
		t.Fatalf("the repaired reply cannot cross the wire: %v", err)
	}
	if tells[1] != "bad \xff" {
		t.Fatalf("the repair rewrote the core's own slice to %q", tells[1])
	}
}

func TestLegacyTabsHaveNoExitCodeAndZeroReachesThePage(t *testing.T) {
	var legacy core.Surfaces
	if err := json.Unmarshal([]byte(`{"tabs":[{"id":"one","label":"run","kind":"terminal","status":"failed"}]}`), &legacy); err != nil {
		t.Fatal(err)
	}
	tab := surfaces(legacy).GetTabs()[0]
	if tab.ExitCode != nil || tab.Stopped || tab.CommandName != "" || tab.Status != "failed" {
		t.Fatalf("legacy result = %+v", tab)
	}
	legacy.Tabs[0].ExitCode = new(int32)
	var page map[string]any
	if err := json.Unmarshal(pagejson.Marshal(surfaces(legacy).GetTabs()[0]), &page); err != nil {
		t.Fatal(err)
	}
	if page["exitCode"] != float64(0) {
		t.Fatalf("successful tab = %+v", page)
	}
}
