package launch

import (
	"context"
	"strings"

	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// DetachWindow opens a window on the daemon at endpoint, which reaches spec.Host if
// there is one. The window runs launcher whenever it needs qrouton. Ending ctx ends a window that is not ready yet.
func DetachWindow(ctx context.Context, bin, launcher, endpoint string, spec WorkbenchSpec, env []string, log string) error {
	if spec.Interactive {
		env = workbench.WithEnv(env, InteractiveEnvVar, "1")
	}
	return detachWindow(ctx, spec.Socket, env, log, readyTimeout, func(ready string) []string {
		argv := []string{bin, endpoint, ready, "--start", strings.Join(spec.Notices, "\n"), "--launcher", launcher}
		if spec.Host != "" {
			argv = append(argv, "--host", spec.Host)
		}
		if spec.Session != "" {
			argv = append(argv, "--session", spec.Session)
		}
		if spec.Scoped {
			return userscope.Wrap(argv, userscope.WorkbenchUnit(), userscope.AvoidOOMKill)
		}
		return argv
	})
}
