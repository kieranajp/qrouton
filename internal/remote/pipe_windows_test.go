package remote

import (
	"bufio"
	"io"
	"os/exec"
	"testing"
	"time"
)

// Catches a pipe that drops either direction, or a child whose exit never ends
// the connection.
func TestPipeCarriesAChildOnWindows(t *testing.T) {
	conn, stdin, stdout, err := pipe()
	if err != nil {
		t.Fatal(err)
	}
	defer conn.Close()
	cmd := exec.Command("powershell", "-NoProfile", "-Command", "[Console]::Out.WriteLine('got ' + [Console]::In.ReadLine())")
	cmd.Stdin, cmd.Stdout = stdin, stdout
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	_ = stdin.Close()
	_ = stdout.Close()
	if err := conn.SetDeadline(time.Now().Add(time.Minute)); err != nil {
		t.Fatal(err)
	}
	if _, err := io.WriteString(conn, "hello\n"); err != nil {
		t.Fatal(err)
	}
	reader := bufio.NewReader(conn)
	if line, err := reader.ReadString('\n'); err != nil || line != "got hello\r\n" {
		t.Fatalf("the child answered %q, %v", line, err)
	}
	if _, err := reader.ReadByte(); err != io.EOF {
		t.Fatalf("after the child exited the connection read %v", err)
	}
	if err := cmd.Wait(); err != nil {
		t.Fatal(err)
	}
}
