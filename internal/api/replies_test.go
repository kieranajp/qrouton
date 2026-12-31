package api

import (
	"encoding/json"
	"reflect"
	"testing"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// Catches a viewport report that loses its place in the order, or a line, on the
// way to the core.
func TestAViewportReportReachesTheCoreWhole(t *testing.T) {
	got := viewportReport(&qroutonv1.ViewportReport{Epoch: 3, Seq: 41, Available: true, Selected: true,
		Intervals: []*qroutonv1.LineInterval{{Line: 1, To: 4}, {Line: 9, To: 9}}})
	want := core.ViewportReport{Epoch: 3, Seq: 41, Available: true, Selected: true,
		Intervals: []workbench.LineInterval{{Line: 1, To: 4}, {Line: 9, To: 9}}}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("the core got %+v, want %+v", got, want)
	}
}

// Catches a running tab shown as one that succeeded.
func TestARunningTabHasNoExitCode(t *testing.T) {
	var held core.Surfaces
	if err := json.Unmarshal([]byte(`{"tabs":[{"id":"running"},{"id":"done","exitCode":0}]}`), &held); err != nil {
		t.Fatal(err)
	}
	tabs := surfaces(held).GetTabs()
	if tabs[0].ExitCode != nil || tabs[1].ExitCode == nil {
		t.Fatalf("exit codes = %v and %v", tabs[0].ExitCode, tabs[1].ExitCode)
	}
}
