//go:build !headless && !windows

package main

import (
	"testing"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/launch"
)

// Catches a host's window that could open one of the host's paths on this
// machine, or restart or revive the daemon here.
func TestARemoteWindowRunsNothingHere(t *testing.T) {
	for _, host := range []string{"", farHost} {
		opts := testPorts(&config.Config{}, "", launch.EditorCommand{}).withHost(host).windowOptions()
		here := host == ""
		if (opts.Relauncher != nil) != here || (opts.Reviver != nil) != here || opts.Opener == nil || opts.Host != host {
			t.Errorf("host %q: relauncher %v, reviver %v, opener %v", host, opts.Relauncher != nil, opts.Reviver != nil, opts.Opener != nil)
		}
		if opened := len(opts.Launcher.Reveal("/p")) + len(opts.Launcher.OpenText("/p")); (opened > 0) != here {
			t.Errorf("host %q: a window's opening commands hold %d words", host, opened)
		}
		if copied := len(opts.Launcher.CopyImage("/p.png")) + len(opts.Launcher.CopyFile("/p.mp4")); !here && copied > 0 {
			t.Errorf("host %q: a window's copying commands hold %d words", host, copied)
		}
	}
}

func (p workbenchPorts) withHost(host string) workbenchPorts {
	p.spec.Host = host
	return p
}
