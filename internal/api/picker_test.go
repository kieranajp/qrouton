package api

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/agentevent"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// Catches the guided line reaching a real terminal before the confirm, on an old
// grant, while it works, or with more than one Enter, and a wait only its own window can see.
func TestGuidedConfirmTypesOneLineAndOneEnterAndEveryWindowSeesTheWait(t *testing.T) {
	typed := filepath.Join(t.TempDir(), "typed")
	b := serveBench(t, func(b *bench, m *session.Manifest) {
		b.launcher.argv = []string{"/bin/sh", "-c", `stty raw -echo; exec cat > "$0"`, typed}
		m.Runner = "claude"
	})
	got := func() string {
		data, _ := os.ReadFile(typed)
		return string(data)
	}
	w := watch(t, b.p)
	terminals, picker := qroutonv1.NewTerminalServiceClient(w), qroutonv1.NewPickerServiceClient(w)
	id := b.conversation()
	attached, err := terminals.Attach(t.Context(), &qroutonv1.AttachRequest{TerminalId: id})
	if err != nil {
		t.Fatal(err)
	}
	life := attached.GetLifetime()
	grant, err := terminals.AcquireControl(t.Context(), &qroutonv1.AcquireControlRequest{TerminalId: id, Lifetime: life,
		Size: &qroutonv1.TerminalSize{Cols: 80, Rows: 24}})
	if err != nil {
		t.Fatal(err)
	}
	eventually(t, "the terminal to be raw", func() bool { _, err := os.Stat(typed); return err == nil })
	b.agent(t)
	_, socket := b.launcher.booted()
	agent := workbench.Handle{Socket: socket, SessionRoot: b.dir}
	if err := agent.RunnerGeneration(t.Context(), "claude", 1); err != nil {
		t.Fatal(err)
	}
	hook := func(name string) {
		t.Helper()
		if err := agent.AgentEvent(t.Context(), workbench.AgentEventRequest{Provider: "claude", Generation: 1, Hook: name, Timestamp: time.Now()}); err != nil {
			t.Fatal(err)
		}
	}
	const draft = "half a thought"
	if _, err := terminals.Write(t.Context(), &qroutonv1.WriteRequest{TerminalId: id, Lifetime: life, Generation: grant.GetGeneration(), Data: []byte(draft)}); err != nil {
		t.Fatal(err)
	}
	eventually(t, "the draft", func() bool { return got() == draft })

	confirm := func(generation uint64) error {
		_, err := picker.Confirm(t.Context(), &qroutonv1.PickerServiceConfirmRequest{Slug: benchSlug, Guided: true,
			TerminalId: id, Lifetime: life, Generation: generation})
		return err
	}
	if err := confirm(grant.GetGeneration() + 1); err == nil || !strings.Contains(err.Error(), ErrNoControl.Error()) {
		t.Fatalf("an old grant = %v", err)
	}
	hook(agentevent.HookUserPromptSubmit)
	if err := confirm(grant.GetGeneration()); err == nil || !strings.Contains(err.Error(), core.ErrAgentWorking.Error()) {
		t.Fatalf("a working agent = %v", err)
	}
	hook(agentevent.HookStop)
	if got() != draft {
		t.Fatalf("a refusal typed %q", got())
	}
	if err := confirm(grant.GetGeneration()); err != nil {
		t.Fatal(err)
	}
	eventually(t, "the line", func() bool { return strings.HasSuffix(got(), "\r") })
	if err := confirm(grant.GetGeneration()); err == nil || !strings.Contains(err.Error(), core.ErrSwitching.Error()) {
		t.Fatalf("a second confirm = %v", err)
	}
	if text := got(); !strings.HasPrefix(text, draft+"\x1b[200~[qrouton] The user pressed Switch to guided.") || strings.Count(text, "\r") != 1 {
		t.Fatalf("typed %q", text)
	}

	other := watch(t, b.p)
	phase := func() string {
		slug := benchSlug
		got, err := qroutonv1.NewEventServiceClient(other).Snapshot(t.Context(), &qroutonv1.EventServiceSnapshotRequest{Session: &slug})
		if err != nil {
			t.Fatal(err)
		}
		return got.GetChrome().GetGuided().GetPhase()
	}
	eventually(t, "another window to see the wait", func() bool { return phase() == "writing" })
	if _, err := qroutonv1.NewPickerServiceClient(other).Cancel(t.Context(), &qroutonv1.PickerServiceCancelRequest{Slug: benchSlug, Guided: true}); err != nil {
		t.Fatal(err)
	}
	eventually(t, "the wait to go", func() bool { return phase() == "" })
	m, err := session.Load(b.dir)
	if err != nil || m.EffectiveMode() != session.ModeAssistant {
		t.Fatalf("after Cancel: %v, %v", m, err)
	}
}
