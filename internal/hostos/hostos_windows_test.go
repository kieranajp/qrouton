package hostos

import (
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"
)

// Catches Git's tools not being found from git itself, or a login shell that
// leaves the directory it was started in.
func TestPosixToolRunsGitsShellWhereItWasStarted(t *testing.T) {
	dir := t.TempDir()
	cmd := exec.Command(PosixTool("sh"), "-lc", "echo here > marker")
	cmd.Dir = dir
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("%s: %v\n%s", cmd.Path, err, out)
	}
	if !filepath.IsAbs(cmd.Path) || !strings.Contains(strings.ToLower(cmd.Path), "git") {
		t.Fatalf("sh = %s, want Git's own", cmd.Path)
	}
	if _, err := os.Stat(filepath.Join(dir, "marker")); err != nil {
		t.Fatal(err)
	}
}

// Catches a kill that ends the child and leaves what it spawned running.
func TestKillTreeEndsTheGrandchild(t *testing.T) {
	marker := filepath.Join(t.TempDir(), "pid")
	cmd := exec.Command("powershell", "-NoProfile", "-Command",
		"$p = Start-Process ping -ArgumentList '-n','300','127.0.0.1' -NoNewWindow -PassThru; "+
			"Set-Content -Path '"+marker+"' -Value $p.Id; Wait-Process $p.Id")
	NewSession(cmd)
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	exited := make(chan struct{})
	go func() { _ = cmd.Wait(); close(exited) }()
	var grandchild int
	waitUntil(t, "the grandchild", func() bool {
		b, _ := os.ReadFile(marker)
		grandchild, _ = strconv.Atoi(strings.TrimSpace(string(b)))
		return grandchild > 0
	})
	if !Alive(grandchild) || !Alive(cmd.Process.Pid) {
		t.Fatal("a running process read as dead")
	}
	if err := KillTree(cmd.Process.Pid); err != nil {
		t.Fatal(err)
	}
	<-exited
	waitUntil(t, "the grandchild to die", func() bool { return !Alive(grandchild) })
	if err := KillTree(cmd.Process.Pid); err != os.ErrProcessDone {
		t.Fatalf("killing a dead tree = %v", err)
	}
}

func TestFileIDTellsFilesApart(t *testing.T) {
	dir := t.TempDir()
	open := func(name string) *os.File {
		f, err := os.OpenFile(filepath.Join(dir, name), os.O_CREATE|os.O_RDWR, 0o600)
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(func() { _ = f.Close() })
		return f
	}
	volume, first, err := FileID(open("a"))
	if err != nil {
		t.Fatal(err)
	}
	if v, again, _ := FileID(open("a")); v != volume || again != first {
		t.Fatal("one file answered two identities")
	}
	if _, other, _ := FileID(open("b")); other == first {
		t.Fatal("two files share an identity")
	}
}

func waitUntil(t *testing.T, what string, done func() bool) {
	t.Helper()
	for deadline := time.Now().Add(20 * time.Second); !done(); time.Sleep(20 * time.Millisecond) {
		if time.Now().After(deadline) {
			t.Fatalf("timed out waiting for %s", what)
		}
	}
}
