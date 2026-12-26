package environ

import (
	"os/exec"
	"path/filepath"
	"testing"
)

// Catches a daemon finding no agent because Windows spells PATH as Path.
func TestAReplacedEnvironmentIsSearchedWhateverTheCaseOfPath(t *testing.T) {
	want, err := exec.LookPath("cmd")
	if err != nil {
		t.Fatal(err)
	}
	Use([]string{"Path=" + filepath.Dir(want)})
	t.Cleanup(Reset)
	if got, err := LookPath("cmd"); err != nil || !filepath.IsAbs(got) {
		t.Fatalf("LookPath = %q, %v", got, err)
	}
	if left := Without([]string{"Path=x", "Other=y"}, "PATH"); len(left) != 1 {
		t.Fatalf("Without left %q", left)
	}
}
