//go:build !headless

package launch

import (
	"strings"

	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
)

func DetachGPUI(bin string, spec WorkbenchSpec, attach bool, env []string, log string) error {
	return detachWindow(spec.Socket, env, log, readyTimeout, func(ready string) []string {
		argv := []string{bin, workbench.GRPCPath(spec.Socket), ready}
		if !attach {
			argv = append(argv, "--start", strings.Join(spec.Notices, "\n"))
		}
		if spec.Scoped {
			return userscope.Wrap(argv, userscope.WorkbenchUnit(), userscope.AvoidOOMKill)
		}
		return argv
	})
}
