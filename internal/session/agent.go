package session

import (
	"errors"
	"os"
	"strconv"
	"strings"
	"syscall"

	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

// ReadAgentPID reads the pid a session's agent.pid records.
func ReadAgentPID(root string) (int, bool) {
	b, err := os.ReadFile(sessionpaths.AgentPID(root))
	if err != nil {
		return 0, false
	}
	pid, err := strconv.Atoi(strings.TrimSpace(string(b)))
	if err != nil || pid <= 0 {
		return 0, false
	}
	return pid, true
}

// AgentAlive reports the pid in a session's agent.pid and whether that supervisor,
// or a runner it left behind in its process group, still runs. A killed workbench
// leaves the file behind, so dead means free.
func AgentAlive(root string) (pid int, alive bool) {
	pid, ok := ReadAgentPID(root)
	if !ok {
		return 0, false
	}
	// Signal 0 probes for the process without delivering anything; EPERM is a
	// live process owned by another user.
	if err := syscall.Kill(pid, 0); err != nil && !errors.Is(err, syscall.EPERM) {
		return pid, GroupAlive(pid)
	}
	return pid, true
}

// GroupAlive reports whether a process group still has anything in it. macOS
// answers EPERM for one left holding only zombies.
func GroupAlive(group int) bool {
	err := syscall.Kill(-group, 0)
	return !errors.Is(err, syscall.ESRCH) && !errors.Is(err, syscall.EPERM)
}
