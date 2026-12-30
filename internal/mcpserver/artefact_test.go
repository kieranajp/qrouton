package mcpserver

import (
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/kieranajp/qrouton/internal/artefact"
	"github.com/kieranajp/qrouton/prompts"
)

func TestCreateArtefactReturnsTheNewPath(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	dir := summarySession(t)
	if err := os.MkdirAll(filepath.Join(dir, "thoughts"), 0o755); err != nil {
		t.Fatal(err)
	}
	message, err := createArtefact(dir, createArtefactInput{Kind: " Research ", Title: "Team sync"}, prompts.Template)
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(message, filepath.Join("thoughts", "shared", "research", "R1-")) {
		t.Fatalf("message = %q", message)
	}
	entries, err := os.ReadDir(filepath.Join(dir, "thoughts", "shared", "research"))
	if err != nil || len(entries) != 1 {
		t.Fatalf("entries = %v, err %v", entries, err)
	}
}

func TestCreateArtefactRejectsABlankTitleAndAnUnknownKind(t *testing.T) {
	dir := summarySession(t)
	if err := os.MkdirAll(filepath.Join(dir, "thoughts"), 0o755); err != nil {
		t.Fatal(err)
	}
	if _, err := createArtefact(dir, createArtefactInput{Kind: "plan", Title: "  "}, prompts.Template); !errors.Is(err, ErrArtefactTitle) {
		t.Fatalf("blank title err = %v", err)
	}
	if _, err := createArtefact(dir, createArtefactInput{Kind: "notes", Title: "x"}, prompts.Template); !errors.Is(err, artefact.ErrUnknownKind) {
		t.Fatalf("unknown kind err = %v", err)
	}
}

// Catches the tool dropping an argument, or an empty list reading as absent.
func TestCreateArtefactPassesAnAuditsSectionsAndFields(t *testing.T) {
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	dir := summarySession(t)
	if err := os.MkdirAll(filepath.Join(dir, "thoughts"), 0o755); err != nil {
		t.Fatal(err)
	}
	create := func(arguments string) (string, error) {
		var input createArtefactInput
		if err := json.Unmarshal([]byte(arguments), &input); err != nil {
			t.Fatal(err)
		}
		return createArtefact(dir, input, prompts.Template)
	}
	if _, err := create(`{"kind":"audit","title":"Screens","sections":[]}`); !errors.Is(err, artefact.ErrNoSections) {
		t.Fatalf("empty sections err = %v", err)
	}
	if _, err := create(`{"kind":"audit","title":"Screens","sections":["Menus"],"fields":["Expected"]}`); err != nil {
		t.Fatal(err)
	}
	paths, err := filepath.Glob(filepath.Join(dir, "thoughts", "shared", "audits", "A1-*.md"))
	if err != nil || len(paths) != 1 {
		t.Fatalf("audits = %v, %v", paths, err)
	}
	body, err := os.ReadFile(paths[0])
	if err != nil {
		t.Fatal(err)
	}
	for _, line := range []string{"sections: [Menus]\n", "fields: [Expected]\n", "\n## Menus\n"} {
		if !strings.Contains(string(body), line) {
			t.Errorf("the audit lacks %q:\n%s", line, body)
		}
	}
}
