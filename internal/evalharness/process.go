package evalharness

import (
	"context"
	"os/exec"

	"github.com/kieranajp/qrouton/internal/hostos"
)

func boundedCommand(ctx context.Context, name string, args ...string) *exec.Cmd {
	cmd := exec.CommandContext(ctx, name, args...)
	hostos.NewGroup(cmd)
	cmd.Cancel = func() error { return hostos.KillTree(cmd.Process.Pid) }
	cmd.WaitDelay = runnerWaitDelay
	return cmd
}
