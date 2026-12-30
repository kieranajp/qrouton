package core

import (
	"errors"
	"testing"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// Catches a rehearsal that starts the watchers, which run git and ask GitHub.
func TestRehearsalStartsNoWatchers(t *testing.T) {
	for _, rehearsal := range []bool{true, false} {
		root, client := t.TempDir(), newFakeClient()
		c := New(Options{Root: root, Config: &config.Config{Root: root}, GitHubCredential: signedOut, Rehearsal: rehearsal}, client, emitFunc(client.Emit))
		socket, err := workbench.NewSocketPath()
		if err := errors.Join(err, c.Start(socket)); err != nil {
			t.Fatal(err)
		}
		c.Dashboard.mu.Lock()
		watching := c.Dashboard.cancel != nil
		c.Dashboard.mu.Unlock()
		c.Shutdown()
		if watching == rehearsal {
			t.Fatalf("rehearsal %v, watching %v", rehearsal, watching)
		}
	}
}
