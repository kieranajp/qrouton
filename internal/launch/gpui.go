//go:build !headless

package launch

import (
	"context"
	"strings"

	"github.com/kieranajp/qrouton/internal/userscope"
)

// DetachGPUI opens a window on the daemon at endpoint, which reaches spec.Host if
// there is one. Ending ctx ends a window that is not ready yet.
func DetachGPUI(ctx context.Context, bin, endpoint string, spec WorkbenchSpec, env []string, log string) error {
	return detachWindow(ctx, spec.Socket, env, log, readyTimeout, func(ready string) []string {
		argv := []string{bin, endpoint, ready, "--start", strings.Join(spec.Notices, "\n")}
		if spec.Host != "" {
			argv = append(argv, "--host", spec.Host)
		}
		if spec.Scoped {
			return userscope.Wrap(argv, userscope.WorkbenchUnit(), userscope.AvoidOOMKill)
		}
		return argv
	})
}
