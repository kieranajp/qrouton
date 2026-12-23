//go:build !windows

package desktop

import (
	"os/exec"

	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

func chime(sessionRoot string) {
	cmd := exec.Command(sessionpaths.NotifyScript(sessionRoot))
	if err := cmd.Start(); err != nil {
		return
	}
	go func() { _ = cmd.Wait() }()
}
