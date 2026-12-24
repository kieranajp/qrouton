//go:build !headless

package main

import (
	"os"

	"github.com/kieranajp/qrouton/internal/desktop"
)

const (
	hasWindow = true

	appDescription = "qrouton opens the workbench. Sessions are assembled in the window, and running it\n" +
		"again opens another window on the same daemon."
)

// window runs the desktop. It is the only code that links a webview.
func (p workbenchPorts) window() error {
	return desktop.Run(desktop.Options{
		Ready:        p.spec.WindowReady,
		Icon:         applicationIcon,
		Version:      version,
		SessionRoot:  p.spec.SessionRoot,
		Resume:       p.spec.Resume,
		Socket:       p.spec.Socket,
		Inspect:      os.Getenv(inspectEnvVar) == "1",
		Ticket:       p.spec.Ticket,
		TicketPrompt: p.spec.TicketPrompt,
		Config:       p.cfg,
		Launcher:     p,
		Relauncher:   p,
		Opener:       p,
		Reviver:      p,
		Notices:      p.spec.Notices,
		Host:         p.spec.Host,
	})
}
