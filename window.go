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
func (p workbenchPorts) window() error { return desktop.Run(p.windowOptions()) }

func (p workbenchPorts) windowOptions() desktop.Options {
	opts := desktop.Options{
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
		Asker:        p.spec.Asker,
	}
	if opts.Host != "" {
		opts.Launcher, opts.Relauncher, opts.Reviver = remotePorts{p}, nil, nil
	}
	return opts
}

// remotePorts has no command for a path, since every path is the host's. A
// window without one neither offers the action nor can run it.
type remotePorts struct{ workbenchPorts }

func (remotePorts) Reveal(string) []string { return nil }

func (remotePorts) OpenText(string) []string { return nil }

func (remotePorts) CopyImage(string) []string { return nil }

func (remotePorts) CopyFile(string) []string { return nil }
