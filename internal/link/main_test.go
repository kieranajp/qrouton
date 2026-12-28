package link

import (
	"fmt"
	"io"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/remote"
	"github.com/kieranajp/qrouton/internal/testenv"
)

// fakeSSHEnvVar makes the test binary an ssh that does what the directory it
// names says.
const fakeSSHEnvVar = "QROUTON_TEST_FAKE_SSH"

func TestMain(m *testing.M) {
	if asker := os.Getenv(remote.AskpassEnvVar); asker != "" && len(os.Args) == 2 {
		os.Exit(remote.Askpass(asker, os.Args[1:]))
	}
	if dir := os.Getenv(fakeSSHEnvVar); dir != "" {
		os.Exit(fakeSSH(dir, os.Args[1:]))
	}
	os.Exit(testenv.Main(m))
}

func says(words string, exit int) int {
	fmt.Fprintln(os.Stderr, words)
	return exit
}

func fakeSSH(dir string, args []string) int {
	role := "relay"
	if slices.Contains(args, "-N") {
		role = "signin"
	}
	if slices.Contains(args, "-O") {
		if does, _ := os.ReadFile(filepath.Join(dir, "exit")); string(does) == "hangs" {
			time.Sleep(time.Minute)
		}
		body, _ := os.ReadFile(filepath.Join(dir, "signin.pids"))
		pids := strings.Fields(string(body))
		if pid, _ := strconv.Atoi(pids[len(pids)-1]); pid > 1 {
			_ = syscall.Kill(pid, syscall.SIGTERM)
		}
		return 0
	}
	runs, err := os.OpenFile(filepath.Join(dir, role+".pids"), os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o600)
	if err != nil {
		return says(err.Error(), 1)
	}
	// Read first, since a test may change it once it sees the pid.
	does, _ := os.ReadFile(filepath.Join(dir, role))
	fmt.Fprintln(runs, os.Getpid())
	switch string(does) {
	case "refuses":
		return says("me@forge: Permission denied (publickey).", 255)
	case "distrusts":
		return says("Host key verification failed.", 255)
	case "unreachable":
		return says("ssh: connect to host forge port 22: No route to host", 255)
	case "hangs", "freezes":
		time.Sleep(time.Minute)
	case "asks", "asks, then hangs":
		if string(does) != "asks" {
			time.Sleep(500 * time.Millisecond)
		}
		ask := exec.Command(os.Getenv("SSH_ASKPASS"), "me@forge's password: ")
		if answer, err := ask.Output(); err != nil || strings.TrimSpace(string(answer)) != "sesame" {
			return says("me@forge: Permission denied (password).", 255)
		}
		if string(does) != "asks" {
			time.Sleep(time.Minute)
		}
	case "full":
		return says("Session open refused by peer", 255)
	case "no daemon":
		return 4
	case "no qrouton":
		return says("sh: qrouton: not found", 127)
	case "old qrouton":
		return 3
	}
	if role == "signin" {
		return share(args[slices.Index(args, "-S")+1])
	}
	daemon, err := net.Dial("unix", filepath.Join(dir, "daemon"))
	if err != nil {
		return 4
	}
	fmt.Print("\nqrouton relay: connected\n")
	ended := make(chan struct{}, 2)
	go func() { _, _ = io.Copy(daemon, os.Stdin); ended <- struct{}{} }()
	go func() { _, _ = io.Copy(os.Stdout, daemon); ended <- struct{}{} }()
	<-ended
	return 0
}

func share(control string) int {
	listener, err := net.Listen("unix", control)
	if err != nil {
		return says(err.Error(), 255)
	}
	for {
		conn, err := listener.Accept()
		if err != nil {
			return 255
		}
		_ = conn.Close()
	}
}
