package desktop

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"go/ast"
	"go/parser"
	"go/token"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/lineartools"
	"github.com/kieranajp/qrouton/internal/placement"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/ticket"
	"github.com/kieranajp/qrouton/internal/vault"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// adapterOllama records which core calls reached the client behind it.
type adapterOllama struct {
	probes   atomic.Int32
	pulled   chan struct{}
	stopped  chan struct{}
	released chan struct{}
}

func newAdapterOllama() *adapterOllama {
	return &adapterOllama{pulled: make(chan struct{}, 1), stopped: make(chan struct{}, 1), released: make(chan struct{})}
}

func (a *adapterOllama) Model(context.Context) (vault.Model, error) {
	a.probes.Add(1)
	return vault.Model{}, vault.ErrModelMissing
}

func (a *adapterOllama) Pull(ctx context.Context, _ func(vault.PullProgress)) error {
	a.pulled <- struct{}{}
	select {
	case <-ctx.Done():
		a.stopped <- struct{}{}
	case <-a.released:
	}
	return ctx.Err()
}

func arrives(t *testing.T, ch <-chan struct{}, what string) {
	t.Helper()
	select {
	case <-ch:
	case <-time.After(5 * time.Second):
		t.Fatal(what)
	}
}

// Catches an adapter method that forwards to the wrong core method, or to none.
// Each bound method gets a row that observes an effect only its own core method has.
func TestEachAdapterMethodReachesItsOwnCoreMethod(t *testing.T) {
	for _, group := range adapterRows() {
		for _, row := range group {
			t.Run(row.method, row.run)
		}
	}
}

func adapterRows() [][]adapterRow {
	return [][]adapterRow{ollamaRows(), dashboardRows(), sessionsRows(), termRows(), windowsRows(), bugReportRows(), chromeRows(),
		assemblyRows(), repositoriesRows(), orgsRows(), pickerRows(), settingsRows(), profilesRows(), firstRunRows(), placementRows()}
}

func ollamaRows() []adapterRow {
	return []adapterRow{
		{"Ollama.Check", func(t *testing.T) {
			rec, conn := recorded(t)
			got, err := (&Ollama{ollama: qroutonv1.NewOllamaServiceClient(conn)}).Check()
			rec.reached(t, "Ollama.Check")
			if err != nil || !strings.Contains(string(got), `"model":"recorded"`) {
				t.Fatalf("Check answered %s, %v", got, err)
			}
		}},
		{"Ollama.Pull", func(t *testing.T) {
			rec, conn := recorded(t)
			if err := (&Ollama{ollama: qroutonv1.NewOllamaServiceClient(conn)}).Pull(); err != nil {
				t.Fatal(err)
			}
			rec.reached(t, "Ollama.Pull")
		}},
		{"Ollama.CancelPull", func(t *testing.T) {
			rec, conn := recorded(t)
			if err := (&Ollama{ollama: qroutonv1.NewOllamaServiceClient(conn)}).CancelPull(); err != nil {
				t.Fatal(err)
			}
			rec.reached(t, "Ollama.CancelPull")
		}},
	}
}

// Catches an adapter that hands the page the status wrapper, or drops the
// error, rather than the text the core refused with.
func TestAnOllamaErrorReachesThePageWithItsOwnText(t *testing.T) {
	rec, conn := recorded(t)
	rec.err = api.ToStatus(core.ErrNoRevealCommand)
	adapter := &Ollama{ollama: qroutonv1.NewOllamaServiceClient(conn)}
	_, checkErr := adapter.Check()
	for name, err := range map[string]error{"Check": checkErr, "Pull": adapter.Pull(), "CancelPull": adapter.CancelPull()} {
		if err == nil || err.Error() != core.ErrNoRevealCommand.Error() || !errors.Is(err, core.ErrUnavailable) {
			t.Fatalf("%s returned %v, want the core's own refusal", name, err)
		}
	}
}

// Catches a desktop that serves the core but never says Hello, or drops the
// client id, which would refuse every call the page makes.
func TestTheOllamaAdapterReachesTheCoreAfterHello(t *testing.T) {
	opts, _ := testOptions(t)
	opts.Config = &config.Config{Root: opts.Root}
	options := coreOptions(opts, func() {})
	options.GitHubCredential = signedOut
	ollama := newAdapterOllama()
	defer close(ollama.released)
	options.Ollama = ollama
	r := newFakeRenderer()
	in, err := startInProcess(func(socket, build string) (*api.InProcess, error) { return api.Start(options, socket, build) },
		opts.Socket, "", r.Emit, newLocalClient(r, opts.Launcher, nil))
	if err != nil {
		t.Fatal(err)
	}
	defer in.Close()
	got, err := (&Ollama{ollama: in.ollama}).Check()
	if err != nil || ollama.probes.Load() != 1 || !strings.Contains(string(got), vault.OllamaModel) {
		t.Fatalf("Check answered %s, %v after %d probes", got, err, ollama.probes.Load())
	}
}

func dashboardRows() []adapterRow {
	return []adapterRow{
		{"Dashboard.Snapshot", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			got := pageOf(t)((&Dashboard{dashboard: a.in.dashboard}).Snapshot())
			if card, _ := got["sessions"].(map[string]any)[a.slug()].(map[string]any); card["pullRequests"] == nil {
				t.Fatalf("Snapshot has no card for %s: %v", a.slug(), got)
			}
		}},
		// Only Refresh can measure the second manifest: the startup measurement has already answered the first.
		{"Dashboard.Refresh", func(t *testing.T) {
			opts, _ := testOptions(t)
			slug := filepath.Base(opts.SessionRoot)
			write := func(names ...string) {
				t.Helper()
				var repos []session.ManifestRepo
				for _, name := range names {
					repos = append(repos, session.ManifestRepo{Org: "acme", Name: name, Role: session.RepoRoleReference, WorktreePath: "src/" + name})
				}
				if err := session.WriteManifest(opts.SessionRoot, session.Manifest{Slug: slug, Mode: session.ModeAssistant, Repos: repos}); err != nil {
					t.Fatal(err)
				}
			}
			measured := func(kernel *core.Core, want int) func() bool {
				return func() bool { return len(kernel.Dashboard.Snapshot().Sessions[slug].Repos) == want }
			}
			write("docs")
			r := newFakeRenderer()
			kernel := testWorkbench(t, r, &opts)
			in := translate(t, kernel, &opts, r)
			waitFor(t, "the startup measurement", measured(kernel, 1))
			write("docs", "web")
			if err := (&Dashboard{dashboard: in.dashboard}).Refresh(); err != nil {
				t.Fatal(err)
			}
			waitFor(t, "Refresh to measure git", measured(kernel, 2))
		}},
	}
}

// adapterWorkbench is a running core opened on one session, with the session's
// own window host and a marker file its commands can write to.
type adapterWorkbench struct {
	kernel *core.Core
	in     *workbenchClient
	r      *fakeRenderer
	boot   *stubBoot
	opts   Options
	host   workbench.WindowHost
	marker string
	rung   string
}

func newAdapterWorkbench(t *testing.T, argv ...string) *adapterWorkbench {
	t.Helper()
	opts, boot := testOptions(t)
	if len(argv) > 0 {
		boot.argv = argv
	}
	marker := filepath.Join(t.TempDir(), "marker")
	boot.reveal = func(path string) []string {
		return []string{"/bin/sh", "-c", `printf %s "$1" > "$2"`, "sh", path, marker}
	}
	boot.copyPic = func(path string) []string {
		return []string{"/bin/sh", "-c", `printf image > "$1"`, "sh", marker}
	}
	rung := filepath.Join(t.TempDir(), "rung")
	boot.chime = []string{"/bin/sh", "-c", `: > "$1"`, "sh", rung}
	r := newFakeRenderer()
	kernel := testWorkbench(t, r, &opts)
	in := translate(t, kernel, &opts, r)
	r.mu.Lock()
	r.draws = acking(in.terminals)
	r.mu.Unlock()
	if err := kernel.OpenSession(opts.SessionRoot, false); err != nil {
		t.Fatal(err)
	}
	socket := boot.socketOf(t, opts.SessionRoot)
	host := (workbench.Handle{Socket: socket, SessionRoot: opts.SessionRoot}).WindowHost()
	return &adapterWorkbench{kernel: kernel, in: in, r: r, boot: boot, opts: opts, host: host, marker: marker, rung: rung}
}

// acking draws terminal output at once and says so, as the page does.
func acking(terminals *terminals) func(event string, payload any) {
	return func(event string, payload any) {
		raw, ok := payload.(json.RawMessage)
		if !ok || !(strings.HasPrefix(event, ptyDataEvent) || strings.HasPrefix(event, windowDataEvent)) {
			return
		}
		var chunk struct {
			TerminalID string `json:"terminalId"`
			Lifetime   string
			Encoded    []byte
			Offset     uint64 `json:",string"`
		}
		if err := json.Unmarshal(raw, &chunk); err != nil {
			panic(err)
		}
		_ = terminals.ack(chunk.TerminalID, chunk.Lifetime, chunk.Offset+uint64(len(chunk.Encoded)))
	}
}

func (a *adapterWorkbench) slug() string { return filepath.Base(a.opts.SessionRoot) }

// marked waits for a command to write want to the marker.
func (a *adapterWorkbench) marked(t *testing.T, want string) {
	t.Helper()
	markedFile(t, a.marker, want)
}

func markedFile(t *testing.T, path, want string) {
	t.Helper()
	waitFor(t, path+" to read "+want, func() bool {
		got, err := os.ReadFile(path)
		return err == nil && strings.Contains(string(got), want)
	})
}

// conversation is the shown session's terminal id, which the chrome carries.
func (a *adapterWorkbench) conversation(t *testing.T) string {
	t.Helper()
	return chromeOf(t, a.kernel, func(f status.Fields) bool { return f.Terminal != "" }).Terminal
}

func (a *adapterWorkbench) open(t *testing.T, opts workbench.WindowOptions) string {
	t.Helper()
	id, err := a.host.Open(context.Background(), opts)
	if err != nil {
		t.Fatal(err)
	}
	return id
}

// document opens a session file as a Markdown tab.
func (a *adapterWorkbench) document(t *testing.T, source, text string) string {
	t.Helper()
	path := filepath.Join(a.opts.SessionRoot, source)
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(text), 0o644); err != nil {
		t.Fatal(err)
	}
	return a.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Label: filepath.Base(source),
		Source: source, Content: text, Format: workbench.FormatMarkdown})
}

// shell opens the user shell the + button does, running script with the marker
// as $1. The page starts it, so nothing runs until Start.
func (a *adapterWorkbench) shell(t *testing.T, script string) string {
	t.Helper()
	a.boot.shell = func(string) []string { return []string{"/bin/sh", "-c", script, "sh", a.marker} }
	id, err := a.kernel.Windows.OpenShell(a.slug())
	if err != nil {
		t.Fatal(err)
	}
	return id
}

// terminal opens a tab running script, which may write to the marker as $1.
func (a *adapterWorkbench) terminal(t *testing.T, script string) string {
	t.Helper()
	return a.open(t, workbench.WindowOptions{Kind: workbench.KindTerminal, Label: "tab", Cwd: a.opts.SessionRoot,
		Command: []string{"/bin/sh", "-c", script, "sh", a.marker}})
}

func (a *adapterWorkbench) tabs(slug string) []string {
	var ids []string
	for _, tab := range a.kernel.Windows.Surfaces(slug).Tabs {
		ids = append(ids, tab.ID)
	}
	return ids
}

func (b *stubBoot) socketOf(t *testing.T, sessionRoot string) string {
	t.Helper()
	var socket string
	waitFor(t, "the session's own control socket", func() bool {
		b.mu.Lock()
		defer b.mu.Unlock()
		socket = b.sockets[sessionRoot]
		return socket != "" && workbench.Answered(socket)
	})
	return socket
}

func encoded(text string) string { return base64.StdEncoding.EncodeToString([]byte(text)) }

const (
	catToMarker  = `cat > "$1"`
	sizeToMarker = `while :; do stty size > "$1"; sleep 0.05; done`
)

func sessionsRows() []adapterRow {
	return []adapterRow{
		{"Sessions.Show", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			sessionDir(t, a.opts.Root, "kraken")
			if err := (&Sessions{sessions: a.in.sessions}).Show("kraken"); err != nil {
				t.Fatal(err)
			}
			if got := a.kernel.Sessions.Current().Slug(); got != "kraken" {
				t.Fatalf("Show left %q on screen", got)
			}
		}},
		{"Sessions.Reload", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			before, _ := a.boot.counts()
			if err := (&Sessions{sessions: a.in.sessions}).Reload(a.slug()); err != nil {
				t.Fatal(err)
			}
			if after, _ := a.boot.counts(); after != before+1 || !a.boot.resumed(a.opts.SessionRoot) {
				t.Fatalf("Reload of a live session asked for %d supervisors, resumed %v", after-before, a.boot.resumed(a.opts.SessionRoot))
			}
		}},
		{"Sessions.SwitchProfile", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			before, _ := a.boot.counts()
			err := (&Sessions{sessions: a.in.sessions}).SwitchProfile(a.slug(), "work")
			if !errors.Is(err, core.ErrProfileUnswitchable) {
				t.Fatalf("SwitchProfile of a session with no claude runner = %v, want the core's refusal", err)
			}
			if after, _ := a.boot.counts(); after != before {
				t.Fatalf("a refused switch asked for %d supervisors", after-before)
			}
		}},
		{"Sessions.ShowDashboard", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			if err := (&Sessions{sessions: a.in.sessions}).ShowDashboard(); err != nil {
				t.Fatal(err)
			}
			if shown := a.kernel.Sessions.Current(); shown != nil {
				t.Fatalf("ShowDashboard left %q on screen", shown.Slug())
			}
			if a.kernel.Sessions.BySlug(a.slug()) == nil {
				t.Fatal("ShowDashboard unloaded the session it hid")
			}
		}},
		{"Sessions.Unload", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			if err := (&Sessions{sessions: a.in.sessions}).Unload(a.slug()); err != nil {
				t.Fatal(err)
			}
			if a.kernel.Sessions.BySlug(a.slug()) != nil {
				t.Fatal("Unload left the session registered")
			}
			if _, err := os.Stat(a.opts.SessionRoot); err != nil {
				t.Fatalf("Unload took the session off disk: %v", err)
			}
		}},
		{"Sessions.Reorder", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			sessionDir(t, a.opts.Root, "kraken")
			rail := func(f status.Fields) []string {
				var slugs []string
				for _, row := range f.Sessions {
					slugs = append(slugs, row.Slug)
				}
				return slugs
			}
			first := rail(chromeOf(t, a.kernel, func(f status.Fields) bool { return len(f.Sessions) == 2 }))
			if err := (&Sessions{sessions: a.in.sessions}).Reorder(first[1], first[0]); err != nil {
				t.Fatal(err)
			}
			a.kernel.Sessions.Touch()
			chromeOf(t, a.kernel, func(f status.Fields) bool {
				got := rail(f)
				return len(got) == 2 && got[0] == first[1] && got[1] == first[0]
			})
		}},
		{"Sessions.CycleSticker", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			sticker, err := (&Sessions{sessions: a.in.sessions}).CycleSticker(a.slug())
			if err != nil {
				t.Fatal(err)
			}
			if m, err := session.Load(a.opts.SessionRoot); err != nil || string(m.Sticker) != sticker {
				t.Fatalf("CycleSticker answered %q, manifest holds %q (%v)", sticker, m.Sticker, err)
			}
		}},
		{"Sessions.Reveal", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			if err := (&Sessions{sessions: a.in.sessions}).Reveal(a.slug()); err != nil {
				t.Fatal(err)
			}
			a.marked(t, a.opts.SessionRoot)
		}},
		{"Sessions.RevealPath", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			inside := filepath.Join(a.opts.SessionRoot, "thoughts")
			if err := os.MkdirAll(inside, 0o755); err != nil {
				t.Fatal(err)
			}
			if err := (&Sessions{sessions: a.in.sessions}).RevealPath(a.slug(), inside); err != nil {
				t.Fatal(err)
			}
			a.marked(t, inside)
		}},
		{"Sessions.CopyAsset", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			shot := filepath.Join(a.opts.SessionRoot, "shot.png")
			if err := os.WriteFile(shot, []byte("x"), 0o644); err != nil {
				t.Fatal(err)
			}
			if err := (&Sessions{sessions: a.in.sessions}).CopyAsset(a.slug(), shot); err != nil {
				t.Fatal(err)
			}
			a.marked(t, "image")
		}},
		{"Sessions.Uncommitted", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			dirty, err := (&Sessions{sessions: a.in.sessions}).Uncommitted(a.slug())
			// nil would reach the page as null, which has no length.
			if err != nil || dirty == nil || len(dirty) != 0 {
				t.Fatalf("a session holding no repositories reported %#v, %v", dirty, err)
			}
			if _, err := (&Sessions{sessions: a.in.sessions}).Uncommitted("kraken"); err == nil {
				t.Fatal("Uncommitted answered for a session that does not exist")
			}
		}},
		{"Sessions.Cleanup", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			if err := (&Sessions{sessions: a.in.sessions}).Cleanup(a.slug()); err != nil {
				t.Fatal(err)
			}
			if _, err := os.Stat(a.opts.SessionRoot); !os.IsNotExist(err) {
				t.Fatalf("Cleanup left the session on disk: %v", err)
			}
		}},
	}
}

func termRows() []adapterRow {
	return []adapterRow{
		{"Term.Start", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.conversation(t)
			if err := a.kernel.Term.Write(id, []byte("x")); !errors.Is(err, core.ErrTerminalNotStarted) {
				t.Fatalf("a write before Start = %v", err)
			}
			if err := (&Term{terminals: a.in.terminals}).Start(id, 80, 24); err != nil {
				t.Fatal(err)
			}
			if err := a.kernel.Term.Write(id, []byte("x")); err != nil {
				t.Fatalf("a write after Start = %v", err)
			}
		}},
		{"Term.Write", func(t *testing.T) {
			marker := filepath.Join(t.TempDir(), "conversation")
			b := newAdapterWorkbench(t, "/bin/sh", "-c", catToMarker, "sh", marker)
			id := b.conversation(t)
			if err := b.in.terminals.start(id, 80, 24); err != nil {
				t.Fatal(err)
			}
			if err := (&Term{terminals: b.in.terminals}).Write(id, encoded("hello\n")); err != nil {
				t.Fatal(err)
			}
			markedFile(t, marker, "hello")
		}},
		{"Term.Reply", func(t *testing.T) {
			marker := filepath.Join(t.TempDir(), "conversation")
			b := newAdapterWorkbench(t, "/bin/sh", "-c", catToMarker, "sh", marker)
			id := b.conversation(t)
			if err := b.in.terminals.start(id, 80, 24); err != nil {
				t.Fatal(err)
			}
			if err := (&Term{terminals: b.in.terminals}).Reply(id, encoded("answer\n")); err != nil {
				t.Fatal(err)
			}
			markedFile(t, marker, "answer")
		}},
		{"Term.Take", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			takes(t, a, a.conversation(t), func(in *workbenchClient, id string) error { return (&Term{terminals: in.terminals}).Take(id) })
		}},
		{"Term.Ack", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			ackReaches(t, a, a.conversation(t), (&Term{terminals: a.in.terminals}).Ack)
		}},
		{"Term.Resize", func(t *testing.T) {
			marker := filepath.Join(t.TempDir(), "conversation")
			b := newAdapterWorkbench(t, "/bin/sh", "-c", sizeToMarker, "sh", marker)
			id := b.conversation(t)
			if err := b.in.terminals.start(id, 80, 24); err != nil {
				t.Fatal(err)
			}
			if err := (&Term{terminals: b.in.terminals}).Resize(id, 132, 50); err != nil {
				t.Fatal(err)
			}
			markedFile(t, marker, "50 132")
		}},
	}
}

// takes has a second window take a terminal the first holds.
func takes(t *testing.T, a *adapterWorkbench, id string, take func(in *workbenchClient, id string) error) {
	t.Helper()
	if err := a.in.terminals.start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	other, page, _ := anotherWindow(t, a)
	if err := other.terminals.start(id, 100, 30); err != nil {
		t.Fatal(err)
	}
	if err := take(other, id); err != nil {
		t.Fatal(err)
	}
	toldHeld(t, page, id, heldTerminal{Held: true, Cols: 100, Rows: 30})
}

// ackReaches sends an ack only the daemon can know is ahead of its output.
func ackReaches(t *testing.T, a *adapterWorkbench, id string, ack func(id, lifetime string, offset uint64) error) {
	t.Helper()
	if err := a.in.terminals.start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	if err := ack(id, a.in.terminals.current(id).lifetime, 1<<40); !errors.Is(err, api.ErrAckAhead) {
		t.Fatalf("an ack past everything sent = %v", err)
	}
}

func windowsRows() []adapterRow {
	return []adapterRow{
		{"Windows.OpenShell", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			a.boot.shell = func(string) []string { return []string{"/bin/cat"} }
			id, err := a.pageWindows(t).OpenShell()
			if err != nil || !slices.Contains(a.tabs(a.slug()), id) {
				t.Fatalf("OpenShell = %q, %v; tabs %v", id, err, a.tabs(a.slug()))
			}
		}},
		{"Windows.OpenDocument", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			_, err := a.pageWindows(t).OpenDocument("thoughts/notes.md")
			if !errors.Is(err, core.ErrNoEditorCommand) {
				t.Fatalf("OpenDocument with no editor = %v", err)
			}
		}},
		{"Windows.OpenDocumentAt", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.document(t, "thoughts/shared/todos/T1-x.md", "- [ ] Merge")
			got, err := (&Windows{windows: a.in.windows}).OpenDocumentAt(a.slug(), "thoughts/shared/todos/T1-x.md", 1)
			if err != nil || got != id {
				t.Fatalf("OpenDocumentAt = %q, %v; want the open tab %q", got, err, id)
			}
		}},
		{"Windows.Select", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			first := a.document(t, "one.md", "# one")
			a.document(t, "two.md", "# two")
			if err := (&Windows{windows: a.in.windows}).Select(a.slug(), first); err != nil {
				t.Fatal(err)
			}
			if got := pageOf(t)((&Windows{windows: a.in.windows}).Surfaces(a.slug()))["selected"]; got != first {
				t.Fatalf("Select left %q selected", got)
			}
		}},
		{"Windows.Reorder", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			a.document(t, "one.md", "# one")
			last := a.document(t, "two.md", "# two")
			if err := (&Windows{windows: a.in.windows}).Reorder(a.slug(), last, 1); err != nil {
				t.Fatal(err)
			}
			if tabs := a.tabs(a.slug()); len(tabs) != 3 || tabs[1] != last {
				t.Fatalf("Reorder left the tabs %v", tabs)
			}
		}},
		{"Windows.Start", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.shell(t, `printf started > "$1"; exec cat`)
			if _, err := os.Stat(a.marker); !os.IsNotExist(err) {
				t.Fatalf("the shell ran before the page started it: %v", err)
			}
			if err := (&Windows{windows: a.in.windows, terminals: a.in.terminals}).Start(id, 80, 24); err != nil {
				t.Fatal(err)
			}
			a.marked(t, "started")
		}},
		{"Windows.Write", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.terminal(t, catToMarker)
			if err := a.in.terminals.start(id, 80, 24); err != nil {
				t.Fatal(err)
			}
			if err := (&Windows{windows: a.in.windows, terminals: a.in.terminals}).Write(id, encoded("typed\n")); err != nil {
				t.Fatal(err)
			}
			a.marked(t, "typed")
		}},
		{"Windows.Reply", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.terminal(t, catToMarker)
			if err := a.in.terminals.start(id, 80, 24); err != nil {
				t.Fatal(err)
			}
			if err := (&Windows{windows: a.in.windows, terminals: a.in.terminals}).Reply(id, encoded("answer\n")); err != nil {
				t.Fatal(err)
			}
			a.marked(t, "answer")
		}},
		{"Windows.Take", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			takes(t, a, a.shell(t, `exec cat`), func(in *workbenchClient, id string) error {
				return (&Windows{windows: in.windows, terminals: in.terminals}).Take(id)
			})
		}},
		{"Windows.Ack", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			ackReaches(t, a, a.shell(t, `exec cat`), (&Windows{terminals: a.in.terminals}).Ack)
		}},
		{"Windows.Resize", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.shell(t, `while :; do stty size >> "$1"; sleep 0.05; done`)
			adapter := &Windows{windows: a.in.windows, terminals: a.in.terminals}
			if err := adapter.Resize(id, 100, 40); err != nil {
				t.Fatalf("resizing a shell the page has not started = %v", err)
			}
			// A started shell writes its size within milliseconds; this only bounds how
			// long a wrongly started one gets to show itself.
			time.Sleep(200 * time.Millisecond)
			if _, err := os.Stat(a.marker); !os.IsNotExist(err) {
				t.Fatalf("a resize started the shell: %v", err)
			}
			if err := a.in.terminals.start(id, 80, 24); err != nil {
				t.Fatal(err)
			}
			a.marked(t, "24 80")
			if err := adapter.Resize(id, 132, 50); err != nil {
				t.Fatal(err)
			}
			a.marked(t, "50 132")
		}},
		{"Windows.Content", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.document(t, "one.md", "# only here")
			if got := pageOf(t)((&Windows{windows: a.in.windows}).Content(id)); !strings.Contains(fmt.Sprint(got["text"]), "only here") {
				t.Fatalf("Content = %v", got)
			}
		}},
		{"Windows.RenderDiagrams", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.document(t, "one.md", "# no diagrams")
			drawn, err := (&Windows{windows: a.in.windows}).RenderDiagrams(id, 1)
			if err != nil || string(drawn) != "[]" {
				t.Fatalf("RenderDiagrams of a page with none = %v, %v", drawn, err)
			}
		}},
		{"Windows.ReportViewport", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.terminal(t, "exec cat")
			if err := (&Windows{windows: a.in.windows}).ReportViewport(id, json.RawMessage(`{"epoch":0,"seq":1,"available":false,"selected":false,"intervals":[]}`)); !errors.Is(err, core.ErrNoViewport) {
				t.Fatalf("a terminal's viewport report = %v, want ErrNoViewport", err)
			}
		}},
		{"Windows.Close", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.document(t, "one.md", "# one")
			if err := (&Windows{windows: a.in.windows}).Close(id); err != nil {
				t.Fatal(err)
			}
			if slices.Contains(a.tabs(a.slug()), id) {
				t.Fatal("Close left the tab open")
			}
		}},
		{"Windows.Surfaces", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.document(t, "one.md", "# one")
			got := pageOf(t)((&Windows{windows: a.in.windows}).Surfaces(a.slug()))
			if tabs, _ := got["tabs"].([]any); got["session"] != a.slug() || len(tabs) != 2 || tabs[1].(map[string]any)["id"] != id {
				t.Fatalf("Surfaces = %v", got)
			}
		}},
		{"Windows.FocusAsset", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			for _, name := range []string{"a.png", "b.png"} {
				if err := os.WriteFile(filepath.Join(a.opts.SessionRoot, name), []byte(name), 0o644); err != nil {
					t.Fatal(err)
				}
			}
			id := a.open(t, workbench.WindowOptions{Kind: workbench.KindDocument, Format: workbench.FormatAssets,
				Assets: []workbench.AssetRef{{Source: "a.png"}, {Source: "b.png"}}})
			if got := pageOf(t)((&Windows{windows: a.in.windows}).FocusAsset(a.slug(), id, 2)); got["currentIndex"] != float64(2) {
				t.Fatalf("FocusAsset = %v", got)
			}
		}},
		{"Windows.SaveAnswers", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.document(t, "thoughts/shared/specs/S1-x.md", "# spec")
			if _, err := (&Windows{windows: a.in.windows}).SaveAnswers(id, "stale", "# answered"); !errors.Is(err, core.ErrDocumentChanged) {
				t.Fatalf("a save against a stale hash = %v, want ErrDocumentChanged", err)
			}
		}},
		{"Windows.SendSpecAnswers", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.document(t, "thoughts/shared/audits/A1-x.md", "# audit")
			if err := (&Windows{windows: a.in.windows, terminals: a.in.terminals}).SendSpecAnswers(id); !errors.Is(err, core.ErrWrongSend) {
				t.Fatalf("sending spec answers from an audit = %v, want ErrWrongSend", err)
			}
		}},
		{"Windows.SendAuditTriage", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			id := a.document(t, "thoughts/shared/specs/S1-x.md", "# spec")
			if err := (&Windows{windows: a.in.windows, terminals: a.in.terminals}).SendAuditTriage(id); !errors.Is(err, core.ErrWrongSend) {
				t.Fatalf("sending audit triage from a spec = %v, want ErrWrongSend", err)
			}
		}},
		{"Windows.SendTodoUpdate", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			for _, source := range []string{"thoughts/shared/specs/S1-x.md", "thoughts/shared/audits/A1-x.md"} {
				id := a.document(t, source, "# x")
				if err := (&Windows{windows: a.in.windows, terminals: a.in.terminals}).SendTodoUpdate(id); !errors.Is(err, core.ErrWrongSend) {
					t.Fatalf("sending a todo update from %s = %v, want ErrWrongSend", source, err)
				}
			}
		}},
	}
}

// queueBugReport asks for a report over the session's socket, as the agent does.
func (a *adapterWorkbench) queueBugReport(t *testing.T, id string) {
	t.Helper()
	reports := a.host.(workbench.BugReportHost)
	if _, err := reports.QueueBugReport(context.Background(), workbench.BugReportRequest{
		ID: id, Title: "title " + id, Body: "body", Deadline: time.Now().Add(time.Hour),
	}); err != nil {
		t.Fatal(err)
	}
}

func bugReportRows() []adapterRow {
	return []adapterRow{
		{"BugReports.Load", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			a.queueBugReport(t, "one")
			if got := pageOf(t)((&BugReports{reports: a.in.bugReports}).Load(a.slug(), "one")); got["title"] != "title one" {
				t.Fatalf("Load = %v", got)
			}
		}},
		{"BugReports.Cancel", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			a.queueBugReport(t, "one")
			if got := pageOf(t)((&BugReports{reports: a.in.bugReports}).Cancel(a.slug(), "one")); got["status"] != workbench.BugReportCancelled {
				t.Fatalf("Cancel = %v", got)
			}
		}},
		{"BugReports.Confirm", func(t *testing.T) {
			// A report superseded by a later one is still cancellable but no
			// longer confirmable, which is what tells the two forwards apart.
			a := newAdapterWorkbench(t)
			a.queueBugReport(t, "one")
			if _, err := a.kernel.BugReports.Cancel(a.slug(), "one"); err != nil {
				t.Fatal(err)
			}
			a.queueBugReport(t, "two")
			if _, err := (&BugReports{reports: a.in.bugReports}).Confirm(a.slug(), "one"); !errors.Is(err, core.ErrBugReportStale) {
				t.Fatalf("confirming a superseded report = %v, want ErrBugReportStale", err)
			}
		}},
	}
}

func chromeRows() []adapterRow {
	return []adapterRow{
		{"Chrome.AgentTree", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			kraken := sessionDir(t, a.opts.Root, "kraken")
			if err := session.WriteManifest(kraken, session.Manifest{Slug: "kraken", Mode: session.ModeAssistant, Runner: "codex"}); err != nil {
				t.Fatal(err)
			}
			if got := pageOf(t)(a.in.chrome.AgentTree("kraken")); got["provider"] != "codex" {
				t.Fatalf("AgentTree of an unbooted session = %v, want its manifest's runner", got)
			}
		}},
		{"Chrome.Snapshot", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			want := chromeOf(t, a.kernel, func(f status.Fields) bool { return f.Slug == a.slug() })
			if got := pageOf(t)(a.in.chrome.Snapshot()); got["slug"] != want.Slug {
				t.Fatalf("Snapshot = %v, want the published %q", got["slug"], want.Slug)
			}
		}},
	}
}

// assemblyCore is a core over an empty sessions root, with no launcher, served
// in process.
func assemblyCore(t *testing.T) (*core.Core, *workbenchClient, string) {
	t.Helper()
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	root := t.TempDir()
	r := newFakeRenderer()
	opts := &Options{Root: root, Config: &config.Config{Root: root}}
	kernel := testWorkbench(t, r, opts)
	return kernel, translate(t, kernel, opts, r), root
}

const offeredTicket = "https://linear.app/issue/LIF-2841"

// unslugged is a draft with a name and no repositories, which Check refuses
// for its repositories and CheckSlug passes unless its slug is taken.
var unslugged = json.RawMessage(`{"name":"Cleanup","entropy":"4f3a","prefix":"feat"}`)

func refusedFor(err error, field assembly.Field) bool {
	return err != nil && errors.Is(err, core.ErrDraftRefused) && strings.HasPrefix(err.Error(), string(field)+":")
}

// listOf parses the bare array an adapter handed the page, failing on the call's error.
func listOf(t *testing.T) func(json.RawMessage, error) []any {
	return func(raw json.RawMessage, err error) []any {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
		var got []any
		if err := json.Unmarshal(raw, &got); err != nil {
			t.Fatal(err)
		}
		return got
	}
}

// entry is the i'th object of a page array.
func entry(t *testing.T, list []any, i int) map[string]any {
	t.Helper()
	if i >= len(list) {
		t.Fatalf("page array %v has no entry %d", list, i)
	}
	got, ok := list[i].(map[string]any)
	if !ok {
		t.Fatalf("page array entry %d = %v, want an object", i, list[i])
	}
	return got
}

func assemblyRows() []adapterRow {
	return []adapterRow{
		{"Assembly.Prefixes", func(t *testing.T) {
			_, in, _ := assemblyCore(t)
			if got, err := (&Assembly{assembly: in.assembly}).Prefixes(); err != nil || len(got) == 0 || !slices.Equal(got, assembly.Prefixes()) {
				t.Fatalf("Prefixes = %v, %v", got, err)
			}
		}},
		{"Assembly.Runners", func(t *testing.T) {
			_, in, _ := assemblyCore(t)
			if _, err := (&Assembly{assembly: in.assembly}).Runners(); !errors.Is(err, core.ErrNoAgentCommand) {
				t.Fatalf("Runners with no launcher = %v, want ErrNoAgentCommand", err)
			}
		}},
		{"Assembly.Check", func(t *testing.T) {
			_, in, _ := assemblyCore(t)
			problems := listOf(t)((&Assembly{assembly: in.assembly}).Check(unslugged))
			if len(problems) != 1 || entry(t, problems, 0)["field"] != string(assembly.FieldRepos) {
				t.Fatalf("Check of a draft with no repositories = %+v", problems)
			}
		}},
		{"Assembly.CheckSlug", func(t *testing.T) {
			_, in, root := assemblyCore(t)
			if err := os.MkdirAll(filepath.Join(root, "cleanup-4f3a"), 0o755); err != nil {
				t.Fatal(err)
			}
			problems := listOf(t)((&Assembly{assembly: in.assembly}).CheckSlug(unslugged))
			if len(problems) != 1 || entry(t, problems, 0)["field"] != string(assembly.FieldName) {
				t.Fatalf("CheckSlug of a taken slug = %+v", problems)
			}
		}},
		{"Assembly.Preview", func(t *testing.T) {
			_, in, _ := assemblyCore(t)
			if got, err := (&Assembly{assembly: in.assembly}).Preview(unslugged); err != nil || got != "feat/cleanup-4f3a" {
				t.Fatalf("Preview = %q, %v", got, err)
			}
		}},
		{"Assembly.Fetch", func(t *testing.T) {
			_, in, _ := assemblyCore(t)
			if _, err := (&Assembly{assembly: in.assembly}).Fetch("not a ticket"); !errors.Is(err, ticket.ErrUnsupportedProvider) {
				t.Fatalf("Fetch of no ticket = %v, want ErrUnsupportedProvider", err)
			}
		}},
		{"Assembly.Pending", func(t *testing.T) {
			kernel, in, _ := assemblyCore(t)
			if _, err := kernel.Offer("lif-2841", ""); err != nil {
				t.Fatal(err)
			}
			if got, err := (&Assembly{assembly: in.assembly}).Pending(); err != nil || got != offeredTicket {
				t.Fatalf("Pending = %q, %v", got, err)
			}
		}},
		{"Assembly.Begin", func(t *testing.T) {
			kernel, in, _ := assemblyCore(t)
			if _, err := kernel.Offer("lif-2841", ""); err != nil {
				t.Fatal(err)
			}
			seed := pageOf(t)((&Assembly{assembly: in.assembly}).Begin())
			if seed["ticket"] != offeredTicket || seed["generation"] == nil || seed["generation"] == float64(0) || kernel.Assembly.Pending() != "" {
				t.Fatalf("Begin = %+v, pending %q", seed, kernel.Assembly.Pending())
			}
		}},
		{"Assembly.End", func(t *testing.T) {
			kernel, in, _ := assemblyCore(t)
			seed := kernel.Assembly.Begin()
			if err := (&Assembly{assembly: in.assembly}).End(uint64(seed.GetGeneration())); err != nil {
				t.Fatal(err)
			}
			if outcome, err := kernel.Offer("lif-2841", ""); err != nil || outcome != assembly.OutcomeQueued {
				t.Fatalf("an offer after End = %q, %v", outcome, err)
			}
		}},
		{"Assembly.Create", func(t *testing.T) {
			_, in, root := assemblyCore(t)
			overlay := &Assembly{assembly: in.assembly}
			seed := pageOf(t)(overlay.Begin())
			draft := json.RawMessage(fmt.Sprintf(`{"name":"Cleanup","entropy":%q,"prefix":"feat"}`, seed["entropy"]))
			if err := overlay.Create(draft); !refusedFor(err, assembly.FieldRepos) {
				t.Fatalf("Create with no editing repository = %v", err)
			}
			if _, err := os.Stat(filepath.Join(root, "cleanup-"+seed["entropy"].(string))); !os.IsNotExist(err) {
				t.Fatalf("a refused Create left a session directory: %v", err)
			}
		}},
	}
}

// repositoriesCore is a core whose cached list holds acme/api, on a machine
// with no GitHub credential, so nothing reaches the network.
func repositoriesCore(t *testing.T) (*workbenchClient, *fakeRenderer) {
	t.Helper()
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("PATH", t.TempDir())
	t.Setenv("GITHUB_TOKEN", "")
	cfg := &config.Config{Root: t.TempDir(), Orgs: []string{"acme"}}
	if err := github.WriteRepoCache(cfg.Orgs, []github.Repo{{Org: "acme", Name: "api", DefaultBranch: "main"}}); err != nil {
		t.Fatal(err)
	}
	r := newFakeRenderer()
	opts := &Options{Root: cfg.Root, Config: cfg}
	kernel := testWorkbench(t, r, opts)
	return translate(t, kernel, opts, r), r
}

func repositoriesRows() []adapterRow {
	return []adapterRow{
		{"Repositories.Cached", func(t *testing.T) {
			in, _ := repositoriesCore(t)
			got := listOf(t)((&Repositories{repos: in.repos}).Cached())
			if len(got) != 1 || entry(t, got, 0)["org"] != "acme" || entry(t, got, 0)["name"] != "api" {
				t.Fatalf("Cached = %+v", got)
			}
		}},
		{"Repositories.Select", func(t *testing.T) {
			in, _ := repositoriesCore(t)
			got := listOf(t)((&Repositories{repos: in.repos}).Select(json.RawMessage(
				`[{"id":"acme/api","role":"editing","base":"main"},{"id":"acme/gone","role":"editing"}]`)))
			if len(got) != 1 {
				t.Fatalf("Select = %+v", got)
			}
			repo, _ := entry(t, got, 0)["Repo"].(map[string]any)
			if base, _ := entry(t, got, 0)["Base"].(string); repo["name"] != "api" || base != "" {
				t.Fatalf("Select = %+v", got)
			}
		}},
		{"Repositories.Branches", func(t *testing.T) {
			in, _ := repositoriesCore(t)
			got := pageOf(t)((&Repositories{repos: in.repos}).Branches("acme/api"))
			if got["default"] != "main" || !slices.Equal(anyStrings(got["branches"]), []string{"main"}) || got["error"] == "" || got["error"] == nil {
				t.Fatalf("Branches with no credential = %+v", got)
			}
		}},
		{"Repositories.Refresh", func(t *testing.T) {
			in, r := repositoriesCore(t)
			if gen, err := (&Repositories{repos: in.repos}).Refresh(); err != nil || gen != 1 {
				t.Fatalf("Refresh answered generation %d, %v", gen, err)
			}
			waitFor(t, "the refresh to complete", func() bool {
				r.mu.Lock()
				payload := r.events["repos:refresh"]
				r.mu.Unlock()
				encoded, _ := json.Marshal(payload)
				return strings.Contains(string(encoded), `"state":"complete"`)
			})
		}},
	}
}

// anyStrings is a page array of strings.
func anyStrings(v any) []string {
	var out []string
	items, _ := v.([]any)
	for _, item := range items {
		s, _ := item.(string)
		out = append(out, s)
	}
	return out
}

func orgsRows() []adapterRow {
	return []adapterRow{
		{"Orgs.List", func(t *testing.T) {
			t.Setenv("XDG_CACHE_HOME", t.TempDir())
			cfg := &config.Config{Root: t.TempDir(), Orgs: []string{"acme", "beta"}}
			r := newFakeRenderer()
			opts := &Options{Root: cfg.Root, Config: cfg}
			in := translate(t, testWorkbench(t, r, opts), opts, r)
			if got, err := (&Orgs{repos: in.repos}).List(); err != nil || !slices.Equal(got, cfg.Orgs) {
				t.Fatalf("List = %v, %v", got, err)
			}
		}},
	}
}

func pickerRows() []adapterRow {
	return []adapterRow{
		{"Picker.Escalate", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			if err := (&Picker{picker: a.in.picker}).Escalate(a.slug()); err != nil {
				t.Fatal(err)
			}
			if a.kernel.Sessions.Current().PendingPicker() == nil {
				t.Fatal("Escalate queued no picker")
			}
		}},
		{"Picker.Load", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			if err := session.WriteManifest(a.opts.SessionRoot, session.Manifest{Slug: a.slug(), Mode: session.ModeAssistant,
				Repos: []session.ManifestRepo{{Org: "acme", Name: "x", Role: session.RepoRoleEditing, Branch: "feat/x"}}}); err != nil {
				t.Fatal(err)
			}
			fields := pageOf(t)((&Picker{picker: a.in.picker}).Load(a.slug()))
			repos, _ := fields["repos"].([]any)
			if fields["branch"] != "feat/x" || len(repos) != 1 || entry(t, repos, 0)["id"] != "acme/x" || entry(t, repos, 0)["locked"] != true {
				t.Fatalf("Load of a session holding acme/x = %+v", fields)
			}
		}},
		{"Picker.Confirm", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			if err := (&Picker{picker: a.in.picker}).Confirm(t.Context(), a.slug(), "", json.RawMessage(`{}`)); !refusedFor(err, assembly.FieldRepos) {
				t.Fatalf("confirming no editing repository = %v", err)
			}
		}},
		{"Picker.Cancel", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			if err := a.kernel.Picker.Escalate(a.slug()); err != nil {
				t.Fatal(err)
			}
			id := a.kernel.Sessions.Current().PendingPicker().ID
			if err := (&Picker{picker: a.in.picker}).Cancel(a.slug(), id); err != nil {
				t.Fatal(err)
			}
			if a.kernel.Sessions.Current().PendingPicker() != nil {
				t.Fatal("Cancel left the picker pending")
			}
		}},
		{"Picker.Abort", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			if err := (&Picker{picker: a.in.picker}).Escalate(a.slug()); err != nil {
				t.Fatal(err)
			}
			// Abort stops an add and answers nothing, so a waiting escalation survives it.
			if ran, err := (&Picker{picker: a.in.picker}).Abort(a.slug()); ran || err != nil {
				t.Fatalf("aborting with no add running = %v, %v", ran, err)
			}
			if a.kernel.Sessions.Current().PendingPicker() == nil {
				t.Fatal("Abort answered the pending escalation")
			}
			if _, err := (&Picker{picker: a.in.picker}).Abort("kraken"); err == nil {
				t.Fatal("aborted an add for a session this workbench is not running")
			}
		}},
	}
}

// settingsCore is a core over a config.json of its own, served in process, on
// a machine whose gh is signed out and appends to the returned marker each
// time it runs.
func settingsCore(t *testing.T, opts Options) (*core.Core, *workbenchClient, *config.Config, string) {
	t.Helper()
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	t.Setenv("HOME", t.TempDir())
	t.Setenv("GITHUB_TOKEN", "")
	bin, marker := t.TempDir(), filepath.Join(t.TempDir(), "gh")
	if err := os.WriteFile(filepath.Join(bin, "gh"), []byte("#!/bin/sh\necho ran >> "+marker+"\nexit 1\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv("PATH", bin)
	cfg := &config.Config{Root: t.TempDir(), Orgs: []string{"acme"}, Editor: []string{"code", "--wait"}}
	if err := config.Save(cfg); err != nil {
		t.Fatal(err)
	}
	opts.Root, opts.Config = cfg.Root, cfg
	if opts.Launcher == nil {
		opts.Launcher = newStubBoot()
	}
	r := newFakeRenderer()
	kernel := testWorkbench(t, r, &opts)
	return kernel, translate(t, kernel, &opts, r), cfg, marker
}

func settingsRows() []adapterRow {
	return []adapterRow{
		{"Settings.Load", func(t *testing.T) {
			_, in, _, _ := settingsCore(t, Options{})
			got := pageOf(t)((&Settings{settings: in.settings}).Load())
			if steps, _ := got["uiScaleSteps"].([]any); got["editor"] != "code --wait" || len(steps) == 0 {
				t.Fatalf("Load = %+v", got)
			}
		}},
		{"Settings.Save", func(t *testing.T) {
			_, in, cfg, _ := settingsCore(t, Options{})
			input, err := json.Marshal(map[string]any{"orgs": []string{"acme"}, "root": cfg.Root, "editor": "vim"})
			if err != nil {
				t.Fatal(err)
			}
			_, err = (&Settings{settings: in.settings}).Save(input)
			file, readErr := config.ReadFile()
			if err != nil || readErr != nil || !slices.Equal(file.Editor, []string{"vim"}) {
				t.Fatalf("Save = %v, config.json editor %q (%v)", err, file.Editor, readErr)
			}
		}},
		{"Settings.AdjustUIScale", func(t *testing.T) {
			_, in, cfg, _ := settingsCore(t, Options{})
			if got, err := (&Settings{settings: in.settings}).AdjustUIScale("in"); err != nil || got != 110 || cfg.EffectiveUIScale() != 110 {
				t.Fatalf("AdjustUIScale(in) = %d, %v; live scale %d", got, err, cfg.EffectiveUIScale())
			}
		}},
		{"Settings.GitHubStatus", func(t *testing.T) {
			_, in, _, marker := settingsCore(t, Options{})
			got := pageOf(t)((&Settings{settings: in.settings}).GitHubStatus())
			if got["state"] != string(github.CredentialSignedOut) || got["variable"] != github.TokenEnvVar() {
				t.Fatalf("GitHubStatus with gh signed out = %+v", got)
			}
			markedFile(t, marker, "ran")
		}},
		{"Settings.Relaunch", func(t *testing.T) {
			relauncher := &recordingRelauncher{}
			_, in, _, _ := settingsCore(t, Options{Relauncher: relauncher})
			if err := (&Settings{settings: in.settings}).Relaunch(); err != nil || relauncher.calls != 1 {
				t.Fatalf("Relaunch = %v after %d relaunches", err, relauncher.calls)
			}
		}},
		{"Settings.OpenConfig", func(t *testing.T) {
			boot := newStubBoot()
			opened := filepath.Join(t.TempDir(), "opened")
			boot.openText = func(path string) []string {
				return []string{"/bin/sh", "-c", `printf %s "$1" > "$2"`, "sh", path, opened}
			}
			_, in, _, _ := settingsCore(t, Options{Launcher: boot})
			if err := (&Settings{settings: in.settings}).OpenConfig(); err != nil {
				t.Fatal(err)
			}
			markedFile(t, opened, config.Path())
		}},
		{"Settings.InstallLinear", func(t *testing.T) {
			_, in, _, _ := settingsCore(t, Options{LinearCommand: []string{"/bin/qrouton", "--linear-issue"}})
			view := pageOf(t)((&Settings{settings: in.settings}).InstallLinear())
			if snippet, _ := view["snippet"].(string); snippet == "" || view["replaces"] == true {
				t.Fatalf("InstallLinear = %+v", view)
			}
			markedFile(t, config.ExpandHome(lineartools.ConfigPath), "--linear-issue")
		}},
	}
}

// profilesCore is a settings core whose launcher lists Claude Code as installed.
func profilesCore(t *testing.T) (*core.Core, *workbenchClient, *config.Config, *stubBoot) {
	t.Helper()
	boot := newStubBoot()
	boot.listed = []assembly.Runner{{ID: "claude", Label: "Claude Code", Installed: true}}
	kernel, in, cfg, _ := settingsCore(t, Options{Launcher: boot})
	return kernel, in, cfg, boot
}

func profilesRows() []adapterRow {
	return []adapterRow{
		{"Profiles.View", func(t *testing.T) {
			_, in, _, _ := profilesCore(t)
			view := pageOf(t)((&Profiles{profiles: in.profiles}).View())
			runners, _ := view["runners"].([]any)
			if len(runners) != 1 || entry(t, runners, 0)["id"] != "claude" {
				t.Fatalf("View = %+v", view)
			}
		}},
		{"Profiles.Suggest", func(t *testing.T) {
			_, in, _, _ := profilesCore(t)
			if got := pageOf(t)((&Profiles{profiles: in.profiles}).Suggest("claude", "Work")); got["dir"] != "~/.claude-work" {
				t.Fatalf("Suggest = %+v", got)
			}
		}},
		{"Profiles.Add", func(t *testing.T) {
			_, in, cfg, _ := profilesCore(t)
			if _, err := (&Profiles{profiles: in.profiles}).Add(json.RawMessage(`{"runner":"claude","label":"Work"}`)); err != nil {
				t.Fatal(err)
			}
			if _, ok := cfg.Profile("claude", "work"); !ok {
				t.Fatal("Add saved no profile")
			}
		}},
		{"Profiles.Rename", func(t *testing.T) {
			kernel, in, cfg, _ := profilesCore(t)
			if _, err := kernel.Profiles.Add(&qroutonv1.ProfileInput{Runner: "claude", Label: "Work"}); err != nil {
				t.Fatal(err)
			}
			if _, err := (&Profiles{profiles: in.profiles}).Rename("claude", "work", "Day job"); err != nil {
				t.Fatal(err)
			}
			if got, _ := cfg.Profile("claude", "work"); got.Label != "Day job" {
				t.Fatalf("Rename left %+v", got)
			}
		}},
		{"Profiles.Delete", func(t *testing.T) {
			kernel, in, cfg, _ := profilesCore(t)
			if _, err := kernel.Profiles.Add(&qroutonv1.ProfileInput{Runner: "claude", Label: "Work"}); err != nil {
				t.Fatal(err)
			}
			if _, err := (&Profiles{profiles: in.profiles}).Delete("claude", "work"); err != nil {
				t.Fatal(err)
			}
			if _, ok := cfg.Profile("claude", "work"); ok {
				t.Fatal("Delete left the profile")
			}
		}},
		{"Profiles.Status", func(t *testing.T) {
			_, in, _, boot := profilesCore(t)
			boot.probe = func(string, config.RunnerProfile) launch.SignIn {
				return launch.SignIn{State: launch.SignInSignedIn}
			}
			got := listOf(t)((&Profiles{profiles: in.profiles}).Status())
			if len(got) != 1 || entry(t, got, 0)["state"] != string(launch.SignInSignedIn) {
				t.Fatalf("Status = %+v", got)
			}
		}},
		{"Profiles.ChooseFolder", func(t *testing.T) {
			// Catches a picker that goes through the core, or the wrong hidden-folder setting.
			rec, conn := recorded(t)
			var hidden []bool
			choose := func(showHidden bool) (string, error) {
				hidden = append(hidden, showHidden)
				return "/picked", nil
			}
			adapter := &Profiles{profiles: qroutonv1.NewProfileServiceClient(conn), choose: choose}
			if got, err := adapter.ChooseFolder(); err != nil || got != "/picked" {
				t.Fatalf("ChooseFolder = %q, %v", got, err)
			}
			if !slices.Equal(hidden, []bool{true}) || len(rec.calls) != 0 {
				t.Fatalf("ChooseFolder passed showHidden %v and reached %v", hidden, rec.calls)
			}
		}},
		{"Profiles.SignIn", func(t *testing.T) {
			a := newAdapterWorkbench(t)
			a.boot.signIn = func(string, config.RunnerProfile) ([]string, error) {
				return []string{"/bin/sh", "-c", `printf signed > "$1"`, "sh", a.marker}, nil
			}
			a.pageWindows(t)
			if _, err := (&Profiles{profiles: a.in.profiles, chrome: a.in.chrome}).SignIn("claude", ""); err != nil {
				t.Fatal(err)
			}
			a.marked(t, "signed")
		}},
	}
}

func firstRunRows() []adapterRow {
	return []adapterRow{
		{"FirstRun.Login", func(t *testing.T) {
			_, in, _, marker := settingsCore(t, Options{})
			if got, err := (&FirstRun{firstRun: in.firstRun}).Login(); err != nil || got != "" {
				t.Fatalf("Login with gh signed out = %q, %v", got, err)
			}
			markedFile(t, marker, "ran")
		}},
		{"FirstRun.ChooseRoot", func(t *testing.T) {
			// Catches a picker that goes through the core, or the wrong hidden-folder setting.
			rec, conn := recorded(t)
			var hidden []bool
			choose := func(showHidden bool) (string, error) {
				hidden = append(hidden, showHidden)
				return "/picked", nil
			}
			adapter := &FirstRun{firstRun: qroutonv1.NewFirstRunServiceClient(conn), choose: choose}
			if got, err := adapter.ChooseRoot(); err != nil || got != "/picked" {
				t.Fatalf("ChooseRoot = %q, %v", got, err)
			}
			if !slices.Equal(hidden, []bool{false}) || len(rec.calls) != 0 {
				t.Fatalf("ChooseRoot passed showHidden %v and reached %v", hidden, rec.calls)
			}
		}},
		{"FirstRun.ThoughtsDefault", func(t *testing.T) {
			_, in, _, _ := settingsCore(t, Options{})
			want := config.DefaultThoughtsRoot("/srv/sessions")
			if got, err := (&FirstRun{firstRun: in.firstRun}).ThoughtsDefault("/srv/sessions"); err != nil || got != want {
				t.Fatalf("ThoughtsDefault = %q, %v, want %q", got, err, want)
			}
		}},
		{"FirstRun.Save", func(t *testing.T) {
			kernel, in, cfg, _ := settingsCore(t, Options{})
			input, err := json.Marshal(map[string]any{"orgs": []string{"acme"}, "root": cfg.Root})
			if err != nil {
				t.Fatal(err)
			}
			result, err := (&FirstRun{firstRun: in.firstRun}).Save(input)
			var got map[string]any
			if err == nil {
				err = json.Unmarshal(result, &got)
			}
			if err != nil || got["relaunching"] == true || !cfg.Snapshot().Welcomed {
				t.Fatalf("Save = %s, %v; welcomed %v", result, err, cfg.Snapshot().Welcomed)
			}
			// The welcome starts a placement check; it must land in this test's config.json, not the user's.
			kernel.Shutdown()
			if file, err := config.ReadFile(); err != nil || file.ThoughtsPlacement == "" {
				t.Fatalf("placement check unfinished at shutdown: %+v, %v", file, err)
			}
		}},
	}
}

func placementRows() []adapterRow {
	return []adapterRow{
		{"Placement.Check", func(t *testing.T) {
			kernel, in, _, _ := settingsCore(t, Options{})
			if err := (&Placement{placement: in.placement}).Check(); err != nil || !kernel.Sessions.Placing() {
				t.Fatalf("Check = %v, placing %v", err, kernel.Sessions.Placing())
			}
		}},
		{"Placement.Report", func(t *testing.T) {
			_, in, _, _ := settingsCore(t, Options{})
			got := pageOf(t)((&Placement{placement: in.placement}).Report())
			if got["misplaced"] == nil || got["skipped"] == nil || got["pending"] == nil {
				t.Fatalf("Report = %+v, want empty lists the page can range over", got)
			}
		}},
		{"Placement.Move", func(t *testing.T) {
			_, in, _, _ := settingsCore(t, Options{})
			got := listOf(t)((&Placement{placement: in.placement}).Move([]string{"ghost"}))
			if len(got) != 1 || entry(t, got, 0)["slug"] != "ghost" || entry(t, got, 0)["result"] != string(placement.ResultRefused) {
				t.Fatalf("Move of no session = %+v", got)
			}
		}},
		{"Placement.Close", func(t *testing.T) {
			kernel, in, _, _ := settingsCore(t, Options{})
			if err := kernel.Placement.Check(); err != nil {
				t.Fatal(err)
			}
			if err := (&Placement{placement: in.placement}).Close(); err != nil || kernel.Sessions.Placing() {
				t.Fatalf("Close = %v, placing %v", err, kernel.Sessions.Placing())
			}
		}},
	}
}

type adapterRow struct {
	method string
	run    func(t *testing.T)
}

// Catches an adapter method added to services.go without a row above, which
// would leave its forward unchecked.
func TestEveryAdapterMethodHasARow(t *testing.T) {
	file, err := parser.ParseFile(token.NewFileSet(), "services.go", nil, 0)
	if err != nil {
		t.Fatal(err)
	}
	rows := map[string]bool{}
	for _, group := range adapterRows() {
		for _, row := range group {
			rows[row.method] = true
		}
	}
	found := 0
	for _, decl := range file.Decls {
		fn, ok := decl.(*ast.FuncDecl)
		if !ok || fn.Recv == nil || !fn.Name.IsExported() {
			continue
		}
		receiver := fn.Recv.List[0].Type
		if star, ok := receiver.(*ast.StarExpr); ok {
			receiver = star.X
		}
		name := receiver.(*ast.Ident).Name + "." + fn.Name.Name
		found++
		if !rows[name] {
			t.Errorf("%s has no row in TestEachAdapterMethodReachesItsOwnCoreMethod", name)
		}
	}
	if found != len(rows) {
		t.Errorf("services.go declares %d adapter methods and there are %d rows", found, len(rows))
	}
}

// Catches the exit criterion regressing: a reloaded page that starts the
// conversation again must be handed its scrollback rather than a blank pane.
func TestASecondStartReplaysTheConversationToThePage(t *testing.T) {
	a := newAdapterWorkbench(t, "/bin/sh", "-c", `printf 'scrollback-marker\n'; exec cat`)
	id := a.conversation(t)
	term := &Term{terminals: a.in.terminals}
	if err := term.Start(id, 80, 24); err != nil {
		t.Fatal(err)
	}
	page := func() map[string]any {
		var got map[string]any
		_ = json.Unmarshal(emitted(t, a.r, ptyDataEvent+id), &got)
		return got
	}
	waitFor(t, "the live output", func() bool {
		data, _ := base64.StdEncoding.DecodeString(fmt.Sprint(page()["encoded"]))
		return strings.Contains(string(data), "scrollback-marker")
	})
	if err := term.Start(id, 100, 30); err != nil {
		t.Fatal(err)
	}
	waitFor(t, "the replay", func() bool {
		got := page()
		data, _ := base64.StdEncoding.DecodeString(fmt.Sprint(got["encoded"]))
		return got["replay"] == true && strings.Contains(string(data), "scrollback-marker")
	})
}

// A page reload is the page mounting every terminal again. It must not end a
// tab, its process or the conversation, and each tab must replay.
func TestAPageReloadKeepsEveryTabItsProcessesAndTheConversation(t *testing.T) {
	conversationPID := filepath.Join(t.TempDir(), "conversation.pid")
	a := newAdapterWorkbench(t, "/bin/sh", "-c", `echo $$ > "$0"; exec cat`, conversationPID)
	a.boot.shell = func(string) []string { return []string{"/bin/sh", "-c", "echo shell-live; exec cat"} }
	term := &Term{terminals: a.in.terminals}
	windows := a.pageWindows(t)
	conversation := a.conversation(t)
	failed := a.terminal(t, `echo failed-output; exit 7`)
	loop := a.terminal(t, `echo $$ > "$1.loop"; sleep 600 & echo $! > "$1.child"; echo loop-live; wait`)
	shell, err := windows.OpenShell()
	if err != nil {
		t.Fatal(err)
	}
	mount := func(cols, rows int) {
		t.Helper()
		_, _ = windows.Surfaces(a.slug())
		if err := term.Start(conversation, cols, rows); err != nil {
			t.Fatal(err)
		}
		for _, id := range []string{failed, loop, shell} {
			if err := windows.Start(id, cols, rows); err != nil {
				t.Fatal(id, err)
			}
		}
	}
	painted := func(id, want string, replay bool) map[string]any {
		t.Helper()
		var got map[string]any
		waitFor(t, id+" to paint "+want, func() bool {
			got = nil
			_ = json.Unmarshal(emitted(t, a.r, windowDataEvent+id), &got)
			data, _ := base64.StdEncoding.DecodeString(fmt.Sprint(got["encoded"]))
			return (!replay || got["replay"] == true) && strings.Contains(string(data), want)
		})
		return got
	}
	mount(80, 24)
	painted(loop, "loop-live", false)
	painted(shell, "shell-live", false)
	pids := []int{readPID(t, conversationPID), readPID(t, a.marker+".loop"), readPID(t, a.marker+".child")}
	waitFor(t, "the failed tab to finish", func() bool {
		read, err := a.host.Read(context.Background(), failed, false)
		return err == nil && read.Terminal != nil && read.Terminal.ExitCode != nil
	})
	opened, err := a.host.List(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	for _, id := range []string{failed, loop, shell} {
		a.r.mu.Lock()
		delete(a.r.events, windowDataEvent+id)
		a.r.mu.Unlock()
	}

	mount(100, 30)

	if got := painted(failed, "failed-output", true); got["exit_code"] != float64(7) {
		t.Fatalf("the failed tab replayed exit_code %v, want 7", got["exit_code"])
	}
	for id, want := range map[string]string{loop: "loop-live", shell: "shell-live"} {
		if got := painted(id, want, true); got["exit_code"] != nil {
			t.Fatalf("live tab %s replayed exit_code %v", id, got["exit_code"])
		}
	}
	after, err := a.host.List(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	if !slices.Equal(after, opened) {
		t.Fatalf("a reload left windows %v, want %v", after, opened)
	}
	for _, pid := range pids {
		if err := syscall.Kill(pid, 0); err != nil {
			t.Fatalf("process %d did not survive the reload: %v", pid, err)
		}
	}
	if got := a.conversation(t); got != conversation {
		t.Fatalf("the conversation became %q, want %q", got, conversation)
	}
}

func readPID(t *testing.T, path string) int {
	t.Helper()
	var pid int
	waitFor(t, path, func() bool {
		data, err := os.ReadFile(path)
		if err != nil {
			return false
		}
		_, err = fmt.Sscan(string(data), &pid)
		return err == nil && pid > 0
	})
	return pid
}

// pageOf parses what an adapter handed the page, failing on the call's error.
func pageOf(t *testing.T) func(json.RawMessage, error) map[string]any {
	return func(raw json.RawMessage, err error) map[string]any {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
		var got map[string]any
		if err := json.Unmarshal(raw, &got); err != nil {
			t.Fatal(err)
		}
		return got
	}
}

func TestSettingsBridgeForwardsBothDraftAndBaselineToRejectAStaleEditor(t *testing.T) {
	_, in, cfg, _ := settingsCore(t, Options{})
	bridge := &Settings{settings: in.settings}
	save := func(editor string) error {
		body := fmt.Sprintf(`{"input":{"editor":%q,"root":%q},"baseline":{"editor":"code --wait","root":%q}}`, editor, cfg.Root, cfg.Root)
		_, err := bridge.Save(json.RawMessage(body))
		return err
	}
	if err := save("zed"); err != nil {
		t.Fatal(err)
	}
	if err := save("vim"); !errors.Is(err, core.ErrSettingsChanged) || !slices.Equal(cfg.Snapshot().Editor, []string{"zed"}) {
		t.Fatalf("stale editor save = %v, live = %v", err, cfg.Snapshot().Editor)
	}
}
