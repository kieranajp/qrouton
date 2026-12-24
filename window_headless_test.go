//go:build headless

package main

import (
	"errors"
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
	detachProcess = func(launch.WorkbenchSpec, []string) error { t.Error("a daemon was started"); return nil }
	err := workbench.WithLaunchLock(func() error { return open(rootContext(t)) })
	if !errors.Is(err, errNoWindow) || !strings.Contains(err.Error(), "qrouton possess") {
		t.Fatalf("plain qrouton = %v", err)
	}
	if err := (workbenchPorts{}).window(); !errors.Is(err, errNoWindow) {
		t.Fatalf("a window process = %v", err)
	}
}
