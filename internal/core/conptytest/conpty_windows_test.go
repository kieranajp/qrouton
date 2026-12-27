package conptytest

import (
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/hostos"
)

const ceiling = 30 * time.Second

type screen struct {
	mu   sync.Mutex
	text strings.Builder
	exit chan int
}

func (s *screen) contains(want string) bool {
	s.mu.Lock()
	defer s.mu.Unlock()
	return strings.Contains(s.text.String(), want)
}

func (s *screen) count(want string) int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return strings.Count(s.text.String(), want)
}

func start(t *testing.T, dir string, argv ...string) (*core.PTY, *screen) {
	t.Helper()
	p, err := core.StartPTY(argv, os.Environ(), dir, "", 80, 24)
	if err != nil {
		t.Fatal(err)
	}
	s := &screen{exit: make(chan int, 1)}
	t.Cleanup(p.Stop)
	go pump(p.Pump, func(b []byte) {
		s.mu.Lock()
		defer s.mu.Unlock()
		s.text.Write(b)
	}, func(code int) { s.exit <- code })
	return p, s
}

// pump names the exit type that core keeps to itself.
func pump[E interface{ ExitCode() int }](run func(func([]byte), func(E)), onData func([]byte), onExit func(int)) {
	run(onData, func(e E) { onExit(e.ExitCode()) })
}

func eventually(t *testing.T, what string, s *screen, done func() bool) {
	t.Helper()
	for deadline := time.Now().Add(ceiling); !done(); time.Sleep(20 * time.Millisecond) {
		if time.Now().After(deadline) {
			s.mu.Lock()
			defer s.mu.Unlock()
			t.Fatalf("timed out waiting for %s; screen: %q", what, s.text.String())
		}
	}
}

func readPID(path string) int {
	b, _ := os.ReadFile(path)
	pid, _ := strconv.Atoi(strings.TrimSpace(string(b)))
	return pid
}

// Catches output that never ends once the child has, lost final output, and an
// exit code dropped on the way.
func TestTheChildsOutputAndExitCodeArrive(t *testing.T) {
	_, s := start(t, t.TempDir(), "cmd", "/c", "echo last words& exit 7")
	select {
	case code := <-s.exit:
		if code != 7 {
			t.Fatalf("exit code = %d, want 7", code)
		}
	case <-time.After(ceiling):
		t.Fatal("the output never ended")
	}
	if !s.contains("last words") {
		t.Fatal("the output was lost")
	}
}

func TestTypingAndResizingReachTheChild(t *testing.T) {
	p, s := start(t, t.TempDir(), "powershell", "-NoLogo", "-NoProfile")
	eventually(t, "a prompt", s, func() bool { return s.contains("PS ") })
	if err := p.Resize(132, 43); err != nil {
		t.Fatal(err)
	}
	if err := p.Write([]byte("'size=' + [Console]::WindowWidth + 'x' + [Console]::WindowHeight\r")); err != nil {
		t.Fatal(err)
	}
	eventually(t, "the new size", s, func() bool { return s.contains("size=132x43") })
	if got := p.Size(); got == nil || got.Cols != 132 || got.Rows != 43 {
		t.Fatalf("size = %+v", got)
	}
}

// Catches a stop that leaves what the child spawned running, or a stopped
// terminal that still answers.
func TestStopGroupLeavesNothingRunning(t *testing.T) {
	dir := t.TempDir()
	marker := filepath.Join(dir, "pid")
	p, s := start(t, dir, "powershell", "-NoProfile", "-Command",
		"$p = Start-Process ping -ArgumentList '-n','300','127.0.0.1' -WindowStyle Hidden -PassThru; "+
			"Set-Content pid $p.Id; Start-Sleep 300")
	eventually(t, "the grandchild", s, func() bool { return readPID(marker) > 0 })
	grandchild := readPID(marker)
	if err := p.StopGroup(); err != nil {
		t.Fatal(err)
	}
	if hostos.Alive(grandchild) {
		t.Fatal("the grandchild outlived its terminal")
	}
	if !p.Done() {
		t.Fatal("the child outlived its terminal")
	}
	if _, ok := p.Foreground(); ok {
		t.Fatal("a stopped terminal still reported a job")
	}
	if err := p.Write([]byte("x")); err == nil {
		t.Fatal("a stopped terminal took input")
	}
}

// Catches Ctrl+C ending the tab instead of the job in it, and a shell that
// reads as busy at its prompt.
func TestTheShellTabSpinsOnlyWhileAJobRunsAndSurvivesCtrlC(t *testing.T) {
	bin := os.Getenv("QROUTON_TEST_BIN")
	if bin == "" {
		t.Skip("QROUTON_TEST_BIN names no qrouton to run the shell command of")
	}
	p, s := start(t, t.TempDir(), bin, "internal", "shell", "--session-root", t.TempDir())
	busy := func(want bool) func() bool {
		return func() bool { got, ok := p.Foreground(); return ok && got == want }
	}
	eventually(t, "a prompt", s, func() bool { return s.contains("PS ") })
	eventually(t, "an idle shell", s, busy(false))
	if err := p.Write([]byte("ping -n 300 127.0.0.1\r")); err != nil {
		t.Fatal(err)
	}
	eventually(t, "a busy shell", s, busy(true))
	eventually(t, "the job's output", s, func() bool { return s.contains("127.0.0.1:") })
	prompts := s.count("PS ")
	if err := p.Write([]byte("\x03")); err != nil {
		t.Fatal(err)
	}
	eventually(t, "an idle shell again", s, busy(false))
	// PowerShell can drop what is typed before its prompt is back.
	eventually(t, "a new prompt", s, func() bool { return s.count("PS ") > prompts })
	if p.Done() {
		t.Fatal("Ctrl+C closed the tab")
	}
	if err := p.Write([]byte("exit 3\r")); err != nil {
		t.Fatal(err)
	}
	code := -1
	eventually(t, "the shell to exit", s, func() bool {
		select {
		case code = <-s.exit:
			return true
		default:
			return false
		}
	})
	if code != 3 {
		t.Fatalf("exit code = %d, want 3", code)
	}
}
