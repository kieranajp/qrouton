package macos

import (
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"

	"github.com/kieranajp/qrouton/internal/gittest"
)

// The checkout holds only the scripts, so a build that is not refused still
// fails, at the compiler.
func TestPackageRefusesProgramsWithDifferentLabels(t *testing.T) {
	const refusal = "commit your changes or set VERSION"
	for name, c := range map[string]struct {
		changed string
		env     []string
		refused bool
	}{
		"edited file":      {changed: "build/common.sh", env: []string{"WITH_GPUI=1", "RELEASE="}, refused: true},
		"untracked file":   {changed: "notes.txt", env: []string{"WITH_GPUI=1", "RELEASE="}, refused: true},
		"clean":            {env: []string{"WITH_GPUI=1", "RELEASE="}},
		"changed release":  {changed: "notes.txt", env: []string{"WITH_GPUI=1", "RELEASE=1.2.3"}},
		"changed, no GPUI": {changed: "notes.txt", env: []string{"RELEASE="}},
	} {
		t.Run(name, func(t *testing.T) {
			root := scriptCheckout(t)
			if c.changed != "" {
				file, err := os.OpenFile(filepath.Join(root, c.changed), os.O_APPEND|os.O_CREATE|os.O_WRONLY, 0o644)
				if err != nil {
					t.Fatal(err)
				}
				if _, err := file.WriteString("\n# changed\n"); err != nil {
					t.Fatal(err)
				}
				if err := file.Close(); err != nil {
					t.Fatal(err)
				}
			}
			cmd := exec.Command("sh", filepath.Join(root, "build/macos/package.sh"))
			cmd.Env = append(os.Environ(), "VERSION=1.2.3", "MACOSX_DEPLOYMENT_TARGET=26.0", "WITH_GPUI=")
			cmd.Env = append(cmd.Env, c.env...)
			out, err := cmd.CombinedOutput()
			if err == nil {
				t.Fatalf("packaged an empty checkout:\n%s", out)
			}
			if got := strings.Contains(string(out), refusal); got != c.refused {
				t.Errorf("refused = %v, want %v:\n%s", got, c.refused, out)
			}
			if !c.refused && !strings.Contains(string(out), "main module") {
				t.Errorf("stopped before the compiler:\n%s", out)
			}
		})
	}
}

func scriptCheckout(t *testing.T) string {
	t.Helper()
	root := t.TempDir()
	for _, name := range []string{"build/common.sh", "build/macos/package.sh", "internal/versionformat/grammar.txt"} {
		data, err := os.ReadFile(filepath.Join("../..", name))
		if err != nil {
			t.Fatal(err)
		}
		gittest.WriteFile(t, root, name, strings.Split(strings.TrimSuffix(string(data), "\n"), "\n")...)
	}
	gittest.Run(t, root, "init", "-q")
	gittest.Run(t, root, "add", ".")
	gittest.Run(t, root, "commit", "-qm", "scripts")
	return root
}
