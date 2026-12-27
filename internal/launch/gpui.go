//go:build !headless && !windows

package launch

import (
	"context"
	"strings"

	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
)

func DetachGPUI(bin string, spec WorkbenchSpec, env []string, log string) error {
	return detachWindow(context.Background(), spec.Socket, env, log, readyTimeout, func(ready string) []string {
		argv := []string{bin, workbench.GRPCPath(spec.Socket), ready, "--start", strings.Join(spec.Notices, "\n")}
		if spec.Scoped {
			return userscope.Wrap(argv, userscope.WorkbenchUnit(), userscope.AvoidOOMKill)
		}
		return argv
	})
}
