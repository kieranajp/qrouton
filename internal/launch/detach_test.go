package launch

import (
	"context"
	"errors"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"reflect"
	"runtime"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// shortDir is a directory for unix sockets. macOS caps the path at 104 bytes and
// the test temp root eats most of that budget.
func shortDir(t *testing.T) string {
	t.Helper()
	dir, err := os.MkdirTemp("/tmp", "qrdetach")
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = os.RemoveAll(dir) })
	return dir
}

func listen(t *testing.T, socket string) {
	t.Helper()
	listener, err := net.Listen("unix", socket)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = listener.Close() })
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			_ = conn.Close()
		}
	}()
}

func TestDetachReturnsOnceTheSocketAnswersAndKeepsTheLog(t *testing.T) {
	dir := shortDir(t)
	socket := filepath.Join(dir, "control.sock")
	listen(t, socket)
	log := filepath.Join(dir, "nested", "workbench.log")

	if err := detach(context.Background(), []string{"/bin/sh", "-c", "echo up; sleep 5"}, os.Environ(), socket, log,
		readyTimeout, readyInterval, workbench.Answered); err != nil {
		t.Fatal(err)
	}
	deadline := time.Now().Add(2 * time.Second)
	for {
		b, err := os.ReadFile(log)
		if err == nil && strings.Contains(string(b), "up") {
			return
		}
		if time.Now().After(deadline) {
			t.Fatalf("log %q never carried the child's output (%v)", log, err)
		}
		time.Sleep(10 * time.Millisecond)
	}
}

// A detach that returned zero while the child died is a prompt with no window
// and no explanation, which is worse than blocking the terminal.
func TestDetachFailsWhenTheChildDiesFirst(t *testing.T) {
	dir := shortDir(t)
	log := filepath.Join(dir, "workbench.log")

	err := Detach(context.Background(), []string{"/bin/sh", "-c", "echo boom >&2; exit 3"}, os.Environ(),
		filepath.Join(dir, "never.sock"), log)
	if !errors.Is(err, ErrWorkbenchExited) {
		t.Fatalf("error = %v, want %v", err, ErrWorkbenchExited)
	}
	if !strings.Contains(err.Error(), log) {
		t.Fatalf("error %q does not point at the log %q", err, log)
	}
	b, readErr := os.ReadFile(log)
	if readErr != nil || !strings.Contains(string(b), "boom") {
		t.Fatalf("log = %q (%v), want the child's stderr", b, readErr)
	}
}

func TestDetachKillsAWorkbenchThatNeverAnswers(t *testing.T) {
	dir := shortDir(t)
	log := filepath.Join(dir, "workbench.log")

	err := detach(context.Background(), []string{"/bin/sh", "-c", "sleep 0.4; echo late"}, os.Environ(),
		filepath.Join(dir, "never.sock"), log, 100*time.Millisecond, 10*time.Millisecond,
		workbench.Answered)
	if !errors.Is(err, ErrWorkbenchNotReady) {
		t.Fatalf("error = %v, want %v", err, ErrWorkbenchNotReady)
	}
	// The child and everything it spawned share its new session, so the sleep
	// dies with it and the log never gains a second line.
	time.Sleep(700 * time.Millisecond)
	if b, _ := os.ReadFile(log); strings.Contains(string(b), "late") {
		t.Fatalf("log = %q, want a child that was killed before it got there", b)
	}
}

// The group signal belongs to the timeout path alone. A child that has already
// been waited for is reaped, and the kernel is free to have given its group id
// to somebody else's processes by the time qrouton signals it.
func TestDetachSignalsTheGroupOnlyWhileTheChildIsAlive(t *testing.T) {
	dir := shortDir(t)
	var killed []int
	original := killProcessGroup
	killProcessGroup = func(pid int) { killed = append(killed, pid) }
	t.Cleanup(func() { killProcessGroup = original })

	err := detach(context.Background(), []string{"/bin/sh", "-c", "exit 3"}, os.Environ(),
		filepath.Join(dir, "never.sock"), filepath.Join(dir, "exited.log"),
		2*time.Second, 10*time.Millisecond, workbench.Answered)
	if !errors.Is(err, ErrWorkbenchExited) {
		t.Fatalf("error = %v, want %v", err, ErrWorkbenchExited)
	}
	if len(killed) != 0 {
		t.Fatalf("a reaped child's group was signalled: %v", killed)
	}

	err = detach(context.Background(), []string{"/bin/sh", "-c", "sleep 5"}, os.Environ(),
		filepath.Join(dir, "never.sock"), filepath.Join(dir, "hung.log"),
		100*time.Millisecond, 10*time.Millisecond, workbench.Answered)
	if !errors.Is(err, ErrWorkbenchNotReady) {
		t.Fatalf("error = %v, want %v", err, ErrWorkbenchNotReady)
	}
	if len(killed) != 1 {
		t.Fatalf("a workbench that never answered was signalled %d times, want once", len(killed))
	}
	original(killed[0])
}

func TestWaitReadyReportsWhatWentWrong(t *testing.T) {
	dir := shortDir(t)
	socket := filepath.Join(dir, "control.sock")
	listen(t, socket)
	if err := waitReady(context.Background(), socket, make(chan error), time.Second, 10*time.Millisecond, workbench.Answered); err != nil {
		t.Fatalf("waitReady on a listening socket = %v, want nil", err)
	}

	exited := make(chan error, 1)
	exited <- errors.New("exit status 1")
	if err := waitReady(context.Background(), filepath.Join(dir, "never.sock"), exited, time.Second, 10*time.Millisecond,
		workbench.Answered); !errors.Is(err, ErrWorkbenchExited) {
		t.Fatalf("waitReady after a dead child = %v, want %v", err, ErrWorkbenchExited)
	}

	err := waitReady(context.Background(), filepath.Join(dir, "never.sock"), make(chan error), 50*time.Millisecond,
		10*time.Millisecond, workbench.Answered)
	if !errors.Is(err, ErrWorkbenchNotReady) {
		t.Fatalf("waitReady with no child = %v, want %v", err, ErrWorkbenchNotReady)
	}
}

func TestWaitReadyDoesNotAcceptAnUnpublishedSocket(t *testing.T) {
	dir := shortDir(t)
	socket := filepath.Join(dir, "control.sock")
	listen(t, socket)
	published := make(chan struct{})
	done := make(chan error, 1)
	go func() {
		done <- waitReady(context.Background(), socket, make(chan error), time.Second, time.Millisecond,
			func(string) bool {
				select {
				case <-published:
					return true
				default:
					return false
				}
			})
	}()
	time.Sleep(20 * time.Millisecond)
	select {
	case err := <-done:
		t.Fatalf("waitReady returned before publication: %v", err)
	default:
	}
	close(published)
	if err := <-done; err != nil {
		t.Fatal(err)
	}
}

// The spec is the only thing the detached process is told, so a field lost in
// the round trip is a workbench that opens on nothing.
func TestWorkbenchSpecRoundTrips(t *testing.T) {
	spec := WorkbenchSpec{SessionRoot: "/sessions/api", Socket: "/tmp/qrouton-sock/501/ab.sock",
		Runner: "codex", Resume: true, Host: "forge", Ticket: "https://linear.app/issue/LIF-2841", TicketPrompt: "Fix it",
		Editor: EditorCommand{Argv: []string{"nvim", "+{line}", "{path}"}, Template: true}}

	argv := WorkbenchArgv("/bin/qrouton", spec)
	if argv[0] != "/bin/qrouton" || argv[1] != "--workbench-spec" || len(argv) != 3 {
		t.Fatalf("workbench argv = %v, want the binary, the marker and one spec", argv)
	}
	parsed, err := ParseWorkbenchSpec(argv[2])
	if err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(parsed, spec) {
		t.Fatalf("parsed spec = %#v, want %#v", parsed, spec)
	}
}

func TestLegacyPlacementIsIgnored(t *testing.T) {
	parsed, err := ParseWorkbenchSpec(`{"session_root":"/sessions/api","socket":"/tmp/a.sock","dock":false}`)
	if err != nil {
		t.Fatal(err)
	}
	if parsed.SessionRoot != "/sessions/api" || parsed.Socket != "/tmp/a.sock" {
		t.Fatalf("parsed legacy spec = %#v", parsed)
	}
	if marshalled := parsed.Marshal(); strings.Contains(marshalled, `"dock"`) {
		t.Fatalf("new spec retained retired placement: %s", marshalled)
	}
}

func TestParseWorkbenchSpecRejectsAnIncompleteOne(t *testing.T) {
	// A workbench with no session is the ordinary case — that window's content is
	// the assembly overlay — so the socket is the only thing it cannot open without.
	for _, spec := range []WorkbenchSpec{
		{SessionRoot: "/sessions/api", Socket: "/tmp/a.sock"},
		{Socket: "/tmp/a.sock"},
	} {
		if _, err := ParseWorkbenchSpec(spec.Marshal()); err != nil {
			t.Fatalf("ParseWorkbenchSpec(%#v) = %v, want it accepted", spec, err)
		}
	}
	if _, err := ParseWorkbenchSpec(WorkbenchSpec{SessionRoot: "/sessions/api"}.Marshal()); !errors.Is(err, ErrWorkbenchSpecIncomplete) {
		t.Fatalf("a spec with no socket = %v, want %v", err, ErrWorkbenchSpecIncomplete)
	}
	if _, err := ParseWorkbenchSpec("not json"); err == nil {
		t.Fatal("ParseWorkbenchSpec accepted a non-JSON spec")
	}
}

// A scoped workbench that lost its own unit or the avoid property would rank
// alongside the sessions oomd is meant to kill first.
func TestWorkbenchArgvScopesOnlyWhenScoped(t *testing.T) {
	spec := WorkbenchSpec{Socket: "/tmp/a.sock"}
	if argv := WorkbenchArgv("/bin/qrouton", spec); argv[0] != "/bin/qrouton" || len(argv) != 3 {
		t.Fatalf("unscoped argv = %q, want it unchanged", argv)
	}
	if !userscope.Supported {
		t.Skip("no systemd scopes on this platform")
	}
	spec.Scoped = true
	argv := strings.Join(WorkbenchArgv("/bin/qrouton", spec), " ")
	for _, want := range []string{"--unit=app-qrouton-", "-p ManagedOOMPreference=avoid", "-- /bin/qrouton --workbench-spec"} {
		if !strings.Contains(argv, want) {
			t.Fatalf("scoped argv = %q, missing %q", argv, want)
		}
	}
}

func windowSpec(t *testing.T, dir string) WorkbenchSpec {
	t.Helper()
	return WorkbenchSpec{Socket: filepath.Join(dir, "host.sock")}
}

// windowBin stands in for qrouton: it runs body with the spec's readiness file
// as $ready.
func windowBin(t *testing.T, dir, body string) string {
	t.Helper()
	path := filepath.Join(dir, "window")
	script := "#!/bin/sh\nready=\"$(dirname \"$0\")/$(printf %s \"$2\" | sed 's/.*\"ready\":\"\\([^\"]*\\)\".*/\\1/')\"\n" + body
	if err := os.WriteFile(path, []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	return path
}

// Catches a launch that returns before its window is up, or one that takes the
// daemon's own readiness for the window's.
func TestDetachDesktopWaitsForItsOwnWindow(t *testing.T) {
	dir := shortDir(t)
	spec := windowSpec(t, dir)
	listen(t, spec.Socket)
	log := filepath.Join(dir, "window.log")
	err := DetachDesktop(t.Context(), windowBin(t, dir, "echo boom; exit 3\n"), spec, os.Environ(), log)
	if !errors.Is(err, ErrWorkbenchExited) || !strings.Contains(err.Error(), log) {
		t.Fatalf("a window that died = %v, want its exit and its log", err)
	}
	if err := DetachDesktop(t.Context(), windowBin(t, dir, "sleep 0.2; printf 1 > \"$ready\"; touch \"$0.up\"; exec sleep 5\n"), spec, os.Environ(), log); err != nil {
		t.Fatal(err)
	}
	if left, _ := filepath.Glob(filepath.Join(dir, "window-*")); len(left) != 0 {
		t.Fatalf("left readiness files %v", left)
	}
}

// Catches a window that acknowledges a file outside the socket directory, or
// creates one its launcher has stopped waiting on.
func TestWindowReadyWritesOnlyTheLaunchersFile(t *testing.T) {
	dir := shortDir(t)
	spec := windowSpec(t, dir)
	if err := spec.WindowReady(); err != nil {
		t.Fatalf("a window nobody waits for = %v", err)
	}
	outside := filepath.Join(filepath.Dir(dir), "window-outside")
	for _, name := range []string{"window-1/../../" + filepath.Base(outside), "host.sock", outside} {
		spec.Ready = name
		if err := spec.WindowReady(); !errors.Is(err, ErrWorkbenchSpecIncomplete) {
			t.Errorf("acknowledged %q: %v", name, err)
		}
	}
	spec.Ready = "window-1"
	if err := spec.WindowReady(); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("acknowledged a launcher that had gone: %v", err)
	}
	path := filepath.Join(dir, spec.Ready)
	if err := os.WriteFile(path, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := spec.WindowReady(); err != nil {
		t.Fatal(err)
	}
	if info, err := os.Stat(path); err != nil || info.Size() == 0 {
		t.Fatalf("the launcher's file is %v, %v", info, err)
	}
	if err := errors.Join(os.Remove(path), os.Symlink(filepath.Join(dir, "elsewhere"), path)); err != nil {
		t.Fatal(err)
	}
	if err := spec.WindowReady(); err == nil {
		t.Fatal("followed a link out of the launcher's file")
	}
}

// A stale file, replacement or live daemon must never satisfy a new window's wait.
func TestGPUIReady(t *testing.T) {
	dir := shortDir(t)
	socket := filepath.Join(dir, "host.sock")
	listen(t, socket)
	listen(t, workbench.GRPCPath(socket))
	log := filepath.Join(dir, "client.log")
	if err := os.WriteFile(filepath.Join(dir, "window-stale"), []byte("failed: stale"), 0o600); err != nil {
		t.Fatal(err)
	}
	for _, test := range []struct {
		name, body string
		want       error
	}{
		{"early exit", "exit 3", ErrWorkbenchExited},
		{"symlink", `rm "$ready"; ln -s "$root/window-stale" "$ready"; sleep 3`, ErrWorkbenchNotReady},
		{"replacement", `rm "$ready"; printf 1 > "$ready"; sleep 3`, ErrWorkbenchNotReady},
		{"timeout", "sleep 3", ErrWorkbenchNotReady},
		{"ready", `printf 1 > "$ready"; sleep .1`, nil},
	} {
		t.Run(test.name, func(t *testing.T) {
			err := detachWindow(t.Context(), socket, os.Environ(), log, 350*time.Millisecond, func(name string) []string {
				if filepath.Base(name) != name || !strings.HasPrefix(name, "window-") {
					t.Fatalf("unsafe readiness name %q", name)
				}
				return []string{"/bin/sh", "-c", `root=$1; ready=$1/$2; ` + test.body, "sh", dir, name}
			})
			if !errors.Is(err, test.want) {
				t.Fatalf("window = %v, want %v", err, test.want)
			}
			if err != nil && strings.Contains(err.Error(), log) {
				t.Fatalf("referred to empty log: %v", err)
			}
			if !workbench.Answered(socket) || !workbench.Answered(workbench.GRPCPath(socket)) {
				t.Fatal("daemon stopped")
			}
		})
	}
}

// Catches a launch that waits out a window which has already given its reason.
func TestGPUIThatCannotDrawAndHangsIsEndedAtOnce(t *testing.T) {
	dir := shortDir(t)
	started := time.Now()
	err := detachWindow(t.Context(), filepath.Join(dir, "host.sock"), os.Environ(), filepath.Join(dir, "client.log"), time.Minute, func(name string) []string {
		return []string{"/bin/sh", "-c", `printf 'cannot draw: no GPU' > "$1"; exec sleep 60`, "sh", filepath.Join(dir, name)}
	})
	if !errors.Is(err, ErrCannotDraw) || !strings.HasSuffix(err.Error(), "no GPU") {
		t.Fatalf("window = %v", err)
	}
	if waited := time.Since(started); waited > 30*time.Second {
		t.Fatalf("waited %v", waited)
	}
}

func TestFullLogPreventsDaemonAndWindowSpawn(t *testing.T) {
	if runtime.GOOS != "linux" {
		t.Skip("requires /dev/full")
	}
	dir := shortDir(t)
	socket := filepath.Join(dir, "host.sock")
	missing := filepath.Join(dir, "no-such-binary")
	for _, err := range []error{
		Detach(context.Background(), []string{missing}, os.Environ(), socket, "/dev/full"),
		DetachDesktop(t.Context(), missing, windowSpec(t, dir), os.Environ(), "/dev/full"),
	} {
		if !errors.Is(err, syscall.ENOSPC) {
			t.Errorf("launch = %v, want full log before exec", err)
		}
	}
}

func TestDetachDesktopReturnsTheReasonAWindowGives(t *testing.T) {
	dir := shortDir(t)
	spec, log := windowSpec(t, dir), filepath.Join(dir, "window.log")
	spec.Host = "forge"
	err := DetachDesktop(t.Context(), windowBin(t, dir, "printf 'failed: no route\\nto forge' > \"$ready\"; exit 1\n"), spec, os.Environ(), log)
	if err == nil || err.Error() != "no route\nto forge" {
		t.Fatalf("a window that gave its reason = %v", err)
	}
	err = DetachDesktop(t.Context(), windowBin(t, dir, "echo boom; exit 1\n"), spec, os.Environ(), log)
	if !errors.Is(err, ErrWorkbenchExited) || !strings.Contains(err.Error(), log) {
		t.Fatalf("a window that gave none = %v, want its log", err)
	}
	spec.Ready = "window-1"
	if err := os.WriteFile(filepath.Join(dir, spec.Ready), nil, 0o600); err != nil {
		t.Fatal(err)
	}
	if err := spec.WindowFailed(errors.New("refused")); err != nil {
		t.Fatal(err)
	}
	if body, _ := os.ReadFile(filepath.Join(dir, spec.Ready)); string(body) != "failed: refused" {
		t.Fatalf("the window wrote %q", body)
	}
}

// Catches a GPUI window whose reason for failing reads as success. No generated
// code is shared by the two languages.
func TestGPUIMarksAFailureAsTheLauncherReadsIt(t *testing.T) {
	source, err := os.ReadFile("../../desktop/src/strings.rs")
	if err != nil {
		t.Fatal(err)
	}
	for name, prefix := range map[string]string{"LAUNCH_FAILED": windowFailed, "CANNOT_DRAW": windowCannotDraw} {
		if want := fmt.Sprintf("%s: &str = %q;", name, prefix); !strings.Contains(string(source), want) {
			t.Errorf("the GPUI strings have no %s", want)
		}
	}
}

// Catches a cancelled attempt that leaves its window, or that window's ssh, running.
func TestDetachDesktopEndsTheWindowAndItsChildWhenCancelled(t *testing.T) {
	dir := shortDir(t)
	pids := filepath.Join(dir, "pids")
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	go func() {
		for ctx.Err() == nil {
			if body, _ := os.ReadFile(pids); strings.Count(string(body), "\n") == 2 {
				cancel()
			}
			time.Sleep(5 * time.Millisecond)
		}
	}()
	bin := windowBin(t, dir, "sleep 30 & echo $! >> \"$(dirname \"$0\")/pids\"; echo $$ >> \"$(dirname \"$0\")/pids\"; wait\n")
	if err := DetachDesktop(ctx, bin, windowSpec(t, dir), os.Environ(), filepath.Join(dir, "window.log")); !errors.Is(err, context.Canceled) {
		t.Fatalf("a cancelled window = %v", err)
	}
	body, _ := os.ReadFile(pids)
	for field := range strings.FieldsSeq(string(body)) {
		pid, _ := strconv.Atoi(field)
		for deadline := time.Now().Add(5 * time.Second); syscall.Kill(pid, 0) == nil; time.Sleep(5 * time.Millisecond) {
			if time.Now().After(deadline) {
				t.Fatalf("process %d outlived the cancel", pid)
			}
		}
	}
}
