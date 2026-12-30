//go:build headless

package main

import (
	"errors"
	"slices"
	"strings"
	"testing"

	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// Catches a build with no window starting a daemon, or waiting its turn to,
// before saying it cannot open one.
func TestHeadlessQroutonPointsAtPossessWithoutTakingTheLaunchLock(t *testing.T) {
	previous := detachProcess
	t.Cleanup(func() { detachProcess = previous })
	detachProcess = func(launch.WorkbenchSpec, []string, openDetached) error { t.Error("a daemon was started"); return nil }
	err := workbench.WithLaunchLock(func() error { return open(rootContext(t)) })
	if !errors.Is(err, errNoWindow) || !strings.Contains(err.Error(), "qrouton possess") {
		t.Fatalf("plain qrouton = %v", err)
	}
	if err := (workbenchPorts{}).window(); !errors.Is(err, errNoWindow) {
		t.Fatalf("a window process = %v", err)
	}
}

// Catches a build with no window offering a flag only a window can honour, or
// answering a mistyped command as if a window were wanted.
func TestHeadlessOffersNothingThatNeedsAWindow(t *testing.T) {
	if help := helpFor(t); strings.Contains(help, "--"+ticketFlag) || !strings.Contains(help, possessName) {
		t.Errorf("help = %q", help)
	}
	for _, flag := range commandLine().Flags {
		for _, name := range []string{desktopFlag, gpuiEndpointFlag} {
			if slices.Contains(flag.Names(), name) {
				t.Errorf("headless launcher accepts --%s", name)
			}
		}
	}
	if err := commandLine().Run([]string{appName, "stop"}); !errors.Is(err, errUnknownCommand) {
		t.Errorf("qrouton stop = %v", err)
	}
}
