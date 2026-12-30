package api

import (
	"bytes"
	"context"
	"fmt"
	"os"
	"path/filepath"
	"sync"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
)

// drawRate is a slow page's, in bytes a second.
const drawRate = 2 << 20

// viewer reads its stream at once into an unbounded queue, as Wails does, and
// draws that queue on one goroutine, as a page does.
type viewer struct {
	t         *testing.T
	id        string
	terminals qroutonv1.TerminalServiceClient
	acks      bool
	// rate is bytes a second, or zero to draw at once.
	rate int

	mu     sync.Mutex
	wake   *sync.Cond
	events []*qroutonv1.Event
	held   int
	peak   int
	paused bool
	ended  error
	drawn  map[string]*picture
}

type picture struct {
	next, acked uint64
	acking      bool
	jumps       int
	total       int
	tail        []byte
	exit        *int32
	// late is output drawn after the exit.
	late bool
	gap  string
}

func openViewer(t *testing.T, path string, acks bool, rate int) *viewer {
	t.Helper()
	raw, err := DialUnix(path)
	if err != nil {
		t.Fatal(err)
	}
	reply, err := qroutonv1.NewWorkbenchServiceClient(raw).Hello(t.Context(), &qroutonv1.HelloRequest{Protocol: ProtocolVersion, ClientName: "viewer"})
	if err != nil {
		t.Fatal(err)
	}
	conn := Identified(raw, reply.GetClientId())
	ctx, cancel := context.WithCancel(context.Background())
	stream, err := qroutonv1.NewEventServiceClient(conn).Subscribe(ctx, &qroutonv1.SubscribeRequest{})
	if err == nil {
		_, err = stream.Header()
	}
	if err != nil {
		cancel()
		t.Fatal(err)
	}
	v := &viewer{t: t, id: reply.GetClientId(), terminals: qroutonv1.NewTerminalServiceClient(conn), acks: acks, rate: rate, drawn: map[string]*picture{}}
	v.wake = sync.NewCond(&v.mu)
	var running sync.WaitGroup
	running.Go(func() { v.read(stream) })
	running.Go(v.draw)
	t.Cleanup(func() {
		cancel()
		running.Wait()
		_ = raw.Close()
	})
	return v
}

func (v *viewer) read(stream grpc.ServerStreamingClient[qroutonv1.SubscribeResponse]) {
	for {
		resp, err := stream.Recv()
		v.mu.Lock()
		if err != nil {
			v.ended = err
			v.wake.Broadcast()
			v.mu.Unlock()
			return
		}
		v.events = append(v.events, resp.GetEvent())
		v.held += len(resp.GetEvent().GetTerminalOutput().GetData())
		v.peak = max(v.peak, v.held)
		v.wake.Broadcast()
		v.mu.Unlock()
	}
}

func (v *viewer) draw() {
	due := time.Now()
	for {
		v.mu.Lock()
		for v.ended == nil && (v.paused || len(v.events) == 0) {
			v.wake.Wait()
		}
		if v.ended != nil {
			v.mu.Unlock()
			return
		}
		event := v.events[0]
		v.events = v.events[1:]
		v.mu.Unlock()
		if size := len(event.GetTerminalOutput().GetData()); v.rate > 0 && size > 0 {
			// Oversleeping one chunk is made up on the next, but idle time is not.
			if now := time.Now(); now.Sub(due) > 20*time.Millisecond {
				due = now
			}
			due = due.Add(time.Duration(size) * time.Second / time.Duration(v.rate))
			time.Sleep(time.Until(due))
		}
		v.mu.Lock()
		v.paint(event)
		v.mu.Unlock()
	}
}

func (v *viewer) paint(event *qroutonv1.Event) {
	if exit := event.GetTerminalExit(); exit != nil {
		v.picture(exit.GetTerminalId()).exit = &exit.Code
	}
	out := event.GetTerminalOutput()
	if out == nil {
		return
	}
	p, data := v.picture(out.GetTerminalId()), out.GetData()
	switch {
	case out.GetReplay():
		p.acked = out.GetOffset()
	case out.GetOffset() == p.next && !out.GetReset_():
	case out.GetOffset() > p.next && out.GetReset_():
		p.jumps++
	default:
		p.gap = fmt.Sprintf("output went from %d to %d, reset %v", p.next, out.GetOffset(), out.GetReset_())
	}
	p.late = p.late || p.exit != nil
	p.next = out.GetOffset() + uint64(len(data))
	p.total += len(data)
	p.tail = append(p.tail, data...)
	p.tail = p.tail[max(0, len(p.tail)-1024):]
	v.held -= len(data)
	v.ack(out.GetTerminalId(), out.GetLifetime(), p, len(data) == 0 && !out.GetReplay())
}

func (v *viewer) ack(id, lifetime string, p *picture, asked bool) {
	if !v.acks || (!asked && (p.acking || p.next-p.acked < terminalAckBytes)) {
		return
	}
	p.acked, p.acking = p.next, true
	offset := p.next
	go func() {
		_, _ = v.terminals.Ack(context.Background(), &qroutonv1.AckRequest{TerminalId: id, Lifetime: lifetime, Offset: offset})
		v.mu.Lock()
		defer v.mu.Unlock()
		p.acking = false
		v.ack(id, lifetime, p, false)
	}()
}

func (v *viewer) picture(id string) *picture {
	if v.drawn[id] == nil {
		v.drawn[id] = &picture{}
	}
	return v.drawn[id]
}

func (v *viewer) seen(id string) picture {
	v.mu.Lock()
	defer v.mu.Unlock()
	p := *v.picture(id)
	p.tail = bytes.Clone(p.tail)
	return p
}

func (v *viewer) pause(paused bool) {
	v.mu.Lock()
	defer v.mu.Unlock()
	v.paused = paused
	v.wake.Broadcast()
}

func (v *viewer) watch(id string) (lifetime string) {
	v.t.Helper()
	reply, err := v.terminals.Attach(v.t.Context(), &qroutonv1.AttachRequest{TerminalId: id, Acks: v.acks})
	if err != nil {
		v.t.Fatal(err)
	}
	return reply.GetLifetime()
}

func (v *viewer) drive(id string) *qroutonv1.WriteRequest {
	v.t.Helper()
	life := v.watch(id)
	reply, err := v.terminals.AcquireControl(v.t.Context(), &qroutonv1.AcquireControlRequest{TerminalId: id, Lifetime: life, Size: &qroutonv1.TerminalSize{Cols: 80, Rows: 24}})
	if err != nil {
		v.t.Fatal(err)
	}
	return &qroutonv1.WriteRequest{TerminalId: id, Lifetime: life, Generation: reply.GetGeneration()}
}

func (v *viewer) write(to *qroutonv1.WriteRequest, text string) {
	v.t.Helper()
	to.Data = []byte(text)
	if _, err := v.terminals.Write(v.t.Context(), to); err != nil {
		v.t.Fatal(err)
	}
}

func (v *viewer) await(what string, id string, within time.Duration, done func(picture) bool) (picture, time.Duration) {
	v.t.Helper()
	began := time.Now()
	for {
		p := v.seen(id)
		if p.gap != "" {
			v.t.Fatal(p.gap)
		}
		if done(p) {
			return p, time.Since(began)
		}
		if time.Since(began) > within {
			v.t.Fatalf("no %s within %v: drew to %d, %d jumps", what, within, p.next, p.jumps)
		}
		time.Sleep(time.Millisecond)
	}
}

// echo types a word into the conversation and times it back to the drawing.
func (v *viewer) echo(to *qroutonv1.WriteRequest, word string) time.Duration {
	v.t.Helper()
	v.write(to, word+"\r")
	_, took := v.await("echo of "+word, to.GetTerminalId(), 20*time.Second, func(p picture) bool { return bytes.Contains(p.tail, []byte(word)) })
	return took
}

var lastLine = []byte("\r\nlast line\r\n")

// finite writes size bytes and a line to end on, then exits 7.
func finite(size int) string {
	return fmt.Sprintf(`yes 0123456789012345678901234567890 | head -c %d; echo; echo last line; exit 7`, size)
}

// serveFlood serves a session over a real socket, whose tab runs script.
func serveFlood(t *testing.T, script string) (hub *Hub, path, conversation, tab string) {
	t.Helper()
	root := t.TempDir()
	dir := filepath.Join(root, "octopus")
	if err := os.Mkdir(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := session.WriteManifest(dir, session.Manifest{Slug: "octopus", Mode: session.ModeAssistant}); err != nil {
		t.Fatal(err)
	}
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	hub = NewHub()
	remote := NewRemote(hub)
	kernel := core.New(core.Options{Root: root, Config: &config.Config{Root: root}, Launcher: &terminalLauncher{shell: []string{"/bin/sh", "-c", script}}}, remote, hub)
	p, err := Serve(kernel, remote, socket, "test-build")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(p.Close)
	path = filepath.Join(privateDir(t), "flood.grpc")
	if err := p.ServeUnix(path); err != nil {
		t.Fatal(err)
	}
	if err := kernel.OpenSession(dir, false); err != nil {
		t.Fatal(err)
	}
	if tab, err = kernel.Windows.OpenShell("octopus"); err != nil {
		t.Fatal(err)
	}
	return hub, path, kernel.Windows.Terminals("octopus")[0].ID, tab
}

// Catches a flood that buries the conversation behind itself on a page slower
// than the terminal: bytes piling up in the client, or an echo that waits.
func TestAFloodedTerminalStaysWithinItsWindow(t *testing.T) {
	t.Parallel()
	hub, path, conversation, tab := serveFlood(t, `read go; yes & sleep 1; kill $!; wait $! 2>/dev/null; `+finite(4_000_000))
	v := openViewer(t, path, true, drawRate)
	agent, shell := v.drive(conversation), v.drive(tab)
	v.write(shell, "go\r")
	v.await("flood", tab, 10*time.Second, func(p picture) bool { return p.total > terminalWindow })
	var slowest time.Duration
	var queued int64
	for i := 0; v.seen(tab).exit == nil; i++ {
		if i == 600 {
			t.Fatal("the flood never ended")
		}
		slowest = max(slowest, v.echo(agent, fmt.Sprintf("word-%d-", i)))
		queued = max(queued, hub.streamFor(v.id).queued.Load())
		time.Sleep(20 * time.Millisecond)
	}
	p := v.seen(tab)
	v.mu.Lock()
	peak := v.peak
	v.mu.Unlock()
	t.Logf("slowest echo %v, peak %d bytes in the client and %d in the daemon, drew %d of %d with %d jumps", slowest, peak, queued, p.total, p.next, p.jumps)
	if slowest > time.Second || peak > 512<<10 || queued > 1<<20 {
		t.Fatal("the flood outran its window")
	}
	if p.jumps == 0 || p.gap != "" || p.late || *p.exit != 7 || !bytes.HasSuffix(p.tail, lastLine) {
		t.Fatalf("ended with exit %d, late %v, %d jumps, %s, on %q", *p.exit, p.late, p.jumps, p.gap, p.tail)
	}
}

// Catches one viewer that has stopped drawing holding up the process, or
// another viewer, or never catching up once it draws again.
func TestPacingLetsAStoppedViewerHoldUpNobody(t *testing.T) {
	t.Parallel()
	_, path, _, tab := serveFlood(t, "read go; "+finite(4_000_000))
	stopped, other := openViewer(t, path, true, 0), openViewer(t, path, true, 0)
	shell := stopped.drive(tab)
	other.watch(tab)
	stopped.pause(true)
	stopped.write(shell, "go\r")
	ended := func(p picture) bool { return p.exit != nil }
	if p, _ := other.await("end for the other viewer", tab, 20*time.Second, ended); !bytes.HasSuffix(p.tail, lastLine) || p.late {
		t.Fatalf("the other viewer ended on %q", p.tail)
	}
	stopped.mu.Lock()
	peak := stopped.peak
	stopped.mu.Unlock()
	if peak > 512<<10 {
		t.Fatalf("the stopped viewer was sent %d bytes", peak)
	}
	stopped.pause(false)
	if p, _ := stopped.await("end for the stopped viewer", tab, 10*time.Second, ended); !bytes.HasSuffix(p.tail, lastLine) || p.late || p.jumps == 0 {
		t.Fatalf("the stopped viewer ended on %q after %d jumps", p.tail, p.jumps)
	}
}

// Catches an older client, which never acks, losing its stream or its last
// lines to a flood it reads more slowly than the terminal writes.
func TestPacingKeepsASlowReaderThatNeverAcksOnItsStream(t *testing.T) {
	t.Parallel()
	hub, path, _, tab := serveFlood(t, "read go; "+finite(6_000_000))
	v := openViewer(t, path, false, 0)
	shell := v.drive(tab)
	stream := hub.streamFor(v.id)
	v.mu.Lock()
	_, err := v.terminals.Write(t.Context(), &qroutonv1.WriteRequest{TerminalId: tab, Lifetime: shell.Lifetime, Generation: shell.Generation, Data: []byte("go\r")})
	time.Sleep(500 * time.Millisecond)
	v.mu.Unlock()
	if err != nil {
		t.Fatal(err)
	}
	p, _ := v.await("end", tab, 20*time.Second, func(p picture) bool { return p.exit != nil })
	if hub.streamFor(v.id) != stream || p.jumps == 0 || p.late || !bytes.HasSuffix(p.tail, lastLine) {
		t.Fatalf("ended on %q after %d jumps, same stream %v", p.tail, p.jumps, hub.streamFor(v.id) == stream)
	}
}
