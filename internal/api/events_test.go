package api

import (
	"bytes"
	"cmp"
	"encoding/json"
	"fmt"
	"reflect"
	"slices"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/placement"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/protobuf/encoding/protojson"
	"google.golang.org/protobuf/proto"
	"google.golang.org/protobuf/reflect/protoreflect"
)

// boolPasses is enough passes to tell every bool in one value from the others.
const boolPasses = 6

// filler gives every field encoding/json writes a value of its own, so a mapper
// cannot drop or swap one unseen. A bool is true in the passes that spell its number.
type filler struct {
	seed        int64
	bools, pass int
}

func distinct[T any](pass int) T {
	var v T
	(&filler{pass: pass}).fill(reflect.ValueOf(&v).Elem())
	return v
}

func (f *filler) fill(v reflect.Value) {
	f.seed++
	if v.Type() == reflect.TypeFor[time.Time]() {
		v.Set(reflect.ValueOf(time.Unix(f.seed, 0).UTC()))
		return
	}
	switch v.Kind() {
	case reflect.Pointer:
		v.Set(reflect.New(v.Type().Elem()))
		f.fill(v.Elem())
	case reflect.String:
		v.SetString(fmt.Sprint("text ", f.seed))
	case reflect.Bool:
		f.bools++
		if f.bools >= 1<<boolPasses {
			panic("too many bools to tell apart in " + fmt.Sprint(boolPasses) + " passes")
		}
		v.SetBool(f.bools>>f.pass&1 == 1)
	case reflect.Int, reflect.Int32, reflect.Int64:
		v.SetInt(f.seed)
	case reflect.Uint32, reflect.Uint64:
		v.SetUint(uint64(f.seed))
	case reflect.Slice:
		v.Set(reflect.MakeSlice(v.Type(), 1, 1))
		f.fill(v.Index(0))
	case reflect.Map:
		key, elem := reflect.New(v.Type().Key()).Elem(), reflect.New(v.Type().Elem()).Elem()
		f.fill(key)
		f.fill(elem)
		v.Set(reflect.MakeMap(v.Type()))
		v.SetMapIndex(key, elem)
	case reflect.Struct:
		for i := range v.NumField() {
			field := v.Type().Field(i)
			if field.Tag.Get("json") != "-" && (field.IsExported() || field.Anonymous) {
				f.fill(v.Field(i))
			}
		}
	default:
		panic("no distinct value for " + v.Type().String())
	}
}

// asJSON decodes JSON the same way from either encoder. protojson quotes wide
// numbers and leaves false out.
func asJSON(t *testing.T, raw []byte, err error) any {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
	decoder := json.NewDecoder(bytes.NewReader(raw))
	decoder.UseNumber()
	var v any
	if err := decoder.Decode(&v); err != nil {
		t.Fatal(err)
	}
	return evened(v)
}

func evened(v any) any {
	switch v := v.(type) {
	case json.Number:
		return v.String()
	case []any:
		for i := range v {
			v[i] = evened(v[i])
		}
	case map[string]any:
		for key := range v {
			if v[key] == false {
				delete(v, key)
				continue
			}
			v[key] = evened(v[key])
		}
	}
	return v
}

func carries(t *testing.T, got proto.Message, want any) {
	t.Helper()
	raw, err := protojson.Marshal(got)
	gotJSON := asJSON(t, raw, err)
	raw, err = json.Marshal(want)
	if wantJSON := asJSON(t, raw, err); !reflect.DeepEqual(gotJSON, wantJSON) {
		t.Fatalf("the message holds\n%v\nwant\n%v", gotJSON, wantJSON)
	}
}

// Catches an event whose mapper drops, swaps or misnames a field, or that
// carries another event's payload.
func TestEveryFieldOfAnEventReachesTheWindow(t *testing.T) {
	p, hub := served(t)
	w := watch(t, p, nil)
	for pass := range boolPasses {
		everyEventIsWhole(t, hub, w, pass)
	}
}

func everyEventIsWhole(t *testing.T, hub *Hub, w window, pass int) {
	ollama, fields, dashboard, tree := distinct[core.OllamaStatus](pass), distinct[status.Fields](pass), distinct[core.DashboardStatus](pass), distinct[status.AgentTree](pass)
	tabs, doc, diagram := distinct[core.Surfaces](pass), distinct[core.Document](pass), distinct[core.RenderedDiagram](pass)
	refresh, progress := distinct[core.RefreshEvent](pass), distinct[core.ProgressEvent](pass)
	for _, tc := range []struct {
		name    string
		publish func()
		payload func(*qroutonv1.Event) proto.Message
		want    any
	}{
		{"ollama", func() { hub.Ollama(ollama) }, func(e *qroutonv1.Event) proto.Message { return e.GetOllama() }, ollama},
		{"chrome", func() { hub.Chrome(fields) }, func(e *qroutonv1.Event) proto.Message { return e.GetChrome() }, fields},
		{"dashboard", func() { hub.Dashboard(dashboard) }, func(e *qroutonv1.Event) proto.Message { return e.GetDashboard() }, dashboard},
		{"agent tree", func() { hub.AgentTree("octopus", tree) }, func(e *qroutonv1.Event) proto.Message { return e.GetAgentTree().GetTree() }, tree},
		{"tabs", func() { hub.WindowsOpened(tabs) }, func(e *qroutonv1.Event) proto.Message { return e.GetWindowsOpened() }, tabs},
		{"document", func() { hub.WindowContent("window-3", doc) }, func(e *qroutonv1.Event) proto.Message { return e.GetWindowContent().GetDocument() }, doc},
		{"diagram", func() { hub.WindowDiagram("window-4", diagram) }, func(e *qroutonv1.Event) proto.Message { return e.GetWindowDiagram().GetDiagram() }, diagram},
		{"repository refresh", func() { hub.RepositoryRefresh(refresh) }, func(e *qroutonv1.Event) proto.Message { return e.GetRepositoryRefresh() }, refresh},
		{"assembly progress", func() { hub.AssemblyProgress(progress) }, func(e *qroutonv1.Event) proto.Message { return e.GetAssemblyProgress() }, progress},
	} {
		t.Run(tc.name, func(t *testing.T) {
			tc.publish()
			got := w.until(t, tc.name, func(*qroutonv1.Event) bool { return true })
			if id := cmp.Or(got.GetWindowContent().GetId(), got.GetWindowDiagram().GetId(), got.GetAgentTree().GetSlug()); id != "" &&
				id != map[string]string{"document": "window-3", "diagram": "window-4", "agent tree": "octopus"}[tc.name] {
				t.Fatalf("the event names %q", id)
			}
			carries(t, tc.payload(got), tc.want)
		})
	}
}

// Catches a reply whose mapper drops, swaps or misnames a field.
func TestEveryFieldOfAReplyIsMapped(t *testing.T) {
	for pass := range boolPasses {
		everyReplyIsWhole(t, pass)
	}
}

func everyReplyIsWhole(t *testing.T, pass int) {
	selection, preview, started := distinct[workbench.AssetSelection](pass), distinct[core.BugReportPreview](pass), distinct[core.StartedSession](pass)
	runners, problem, outcome := distinct[assembly.Runner](pass), distinct[assembly.Problem](pass), distinct[placement.Outcome](pass)
	picked := distinct[session.RepoSelection](pass)
	for _, tc := range []struct {
		name string
		got  proto.Message
		want any
	}{
		{"asset selection", assetSelection(selection), selection},
		{"bug report", bugReportPreview(preview), preview},
		{"started session", startedSession(started), started},
		{"runner", runner(runners), runners},
		{"draft problem", draftProblem(problem), problem},
		{"placement outcome", placementOutcome(outcome), outcome},
		{"repository selection", repoSelection(picked), picked},
	} {
		t.Run(tc.name, func(t *testing.T) { carries(t, tc.got, tc.want) })
	}
}

// Catches a time nobody has set being sent as year one, which a window would
// draw as checked long ago.
func TestAnUnsetTimeIsLeftOut(t *testing.T) {
	got := dashboardStatus(core.DashboardStatus{})
	if got.CheckedAt != nil || got.PausedUntil != nil {
		t.Fatalf("an unchecked dashboard has times %v and %v", got.CheckedAt, got.PausedUntil)
	}
}

// filledIn fails when want leaves a field empty, since a mapper that drops that
// field would still match it.
func filledIn(t *testing.T, want protoreflect.Message) {
	t.Helper()
	fields := want.Descriptor().Fields()
	for i := range fields.Len() {
		if !want.Has(fields.Get(i)) {
			t.Fatalf("the test leaves %s empty", fields.Get(i).FullName())
		}
	}
}

// Catches terminal output that loses its replay, first, reset or exit marks,
// after which a window answers old queries or leaves an ended tab open.
func TestEveryFieldOfTerminalOutputReachesTheWindow(t *testing.T) {
	b := serveBench(t, nil)
	w := watch(t, b.p, nil)
	hub := b.p.remote.hub
	tab, err := b.p.core.Windows.OpenShell(benchSlug)
	if err != nil {
		t.Fatal(err)
	}
	conversation := b.conversation()
	code := 2
	for _, tc := range []struct {
		id   string
		kind core.TerminalKind
		want qroutonv1.TerminalKind
	}{
		{conversation, core.TerminalConversation, qroutonv1.TerminalKind_TERMINAL_KIND_CONVERSATION},
		{tab, core.TerminalTab, qroutonv1.TerminalKind_TERMINAL_KIND_TAB},
	} {
		lifetime := w.attach(t, tc.id)
		hub.TerminalOutput(tc.kind, tc.id, core.Output{Data: []byte("\x1b[31mred\xff"), Offset: 6, Replay: true, First: true, Reset: true, Modes: "\x1b[?1h", ExitCode: &code})
		hub.TerminalExit(tc.kind, tc.id, 4)
		exit, modes := int32(2), "\x1b[?1h"
		want := &qroutonv1.TerminalOutput{TerminalId: tc.id, Kind: tc.want, Data: []byte("\x1b[31mred\xff"), Offset: 6,
			Replay: true, First: true, Reset_: true, Modes: &modes, ExitCode: &exit, Lifetime: lifetime}
		filledIn(t, want.ProtoReflect())
		got := w.until(t, "output marked first", func(e *qroutonv1.Event) bool { return e.GetTerminalOutput().GetFirst() })
		if !proto.Equal(got.GetTerminalOutput(), want) {
			t.Fatalf("the window got %v, want %v", got.GetTerminalOutput(), want)
		}
		wantExit := &qroutonv1.TerminalExit{TerminalId: tc.id, Kind: tc.want, Code: 4, Lifetime: lifetime}
		filledIn(t, wantExit.ProtoReflect())
		got = w.until(t, "the exit", func(e *qroutonv1.Event) bool { return e.GetTerminalExit() != nil })
		if !proto.Equal(got.GetTerminalExit(), wantExit) {
			t.Fatalf("the window got %v, want %v", got.GetTerminalExit(), wantExit)
		}
	}
}

// Catches a zoom on the host resizing every window, not only the one that follows it.
func TestAHostZoomReachesOnlyTheWindowThatFollowsIt(t *testing.T) {
	b := serveBench(t, nil)
	hub := b.p.remote.hub
	scales := func(w window) (got []int32) {
		w.until(t, "the mark", func(e *qroutonv1.Event) bool {
			if e.GetUiScale() != nil {
				got = append(got, e.GetUiScale().GetScale())
			}
			return e.GetAssemblyRequested() != nil
		})
		return got
	}
	following := subscribeAs(t, b.p, &qroutonv1.SubscribeRequest{Session: text(""), FollowHost: true})
	own := watch(t, b.p, text(""))
	hub.UIScale(130)
	hub.AssemblyRequested("mark", nil)
	if got := scales(following); !slices.Equal(got, []int32{130}) {
		t.Fatalf("the window following the host was sent scales %v", got)
	}
	if got := scales(own); len(got) != 0 {
		t.Fatalf("a window with a scale of its own was sent %v", got)
	}
}
