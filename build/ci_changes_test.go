package build_test

import (
	"bytes"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

func classifyPaths(t *testing.T, paths ...string) map[string]string {
	t.Helper()
	cmd := exec.Command("bash", "ci-changes.sh", "--stdin")
	var input string
	if len(paths) > 0 {
		input = strings.Join(paths, "\n") + "\n"
	}
	cmd.Stdin = strings.NewReader(input)
	var out, stderr bytes.Buffer
	cmd.Stdout = &out
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		t.Fatalf("ci-changes.sh failed: %v\n%s", err, stderr.String())
	}
	got := make(map[string]string)
	for _, line := range strings.Split(strings.TrimSpace(out.String()), "\n") {
		k, v, ok := strings.Cut(line, "=")
		if !ok {
			t.Fatalf("malformed output line %q", line)
		}
		got[k] = v
	}
	return got
}

func wantJobs(enabled ...string) map[string]string {
	all := map[string]string{
		"browser":  "false",
		"go":       "false",
		"gpui":     "false",
		"headless": "false",
		"service":  "false",
		"deb":      "false",
		"macos":    "false",
	}
	for _, job := range enabled {
		all[job] = "true"
	}
	return all
}

// Catches misrouted PR path filters that skip affected CI jobs or fail closed on unknown paths.
func TestCIChangesClassifier(t *testing.T) {
	all7 := []string{"browser", "go", "gpui", "headless", "service", "deb", "macos"}
	goFam := []string{"go", "gpui", "headless", "service", "deb", "macos"}

	cases := []struct {
		name  string
		paths []string
		want  map[string]string
	}{
		{"docs only", []string{"docs/development.md"}, wantJobs()},
		{"root markdown", []string{"README.md"}, wantJobs()},
		{"comment policy", []string{"comment-discipline.json"}, wantJobs()},
		{"release workflow", []string{".github/workflows/release.yml"}, wantJobs()},
		{"logo mark", []string{"docs/brand/logo-mark.svg"}, wantJobs("go", "deb", "macos")},
		{"gpui only", []string{"desktop/src/main.rs"}, wantJobs("gpui")},
		{"probe only", []string{"probe/src/lib.rs"}, wantJobs("go")},
		{"rpc-rs", []string{"rpc-rs/src/lib.rs"}, wantJobs("go", "gpui")},
		{"proto schema", []string{"proto/qrouton/v1/workbench.proto"}, wantJobs(goFam...)},
		{"buf yaml", []string{"buf.yaml"}, wantJobs(goFam...)},
		{"playwright tests", []string{"internal/desktop/frontend/tests/app.spec.js"}, wantJobs("browser")},
		{"nerd font", []string{"internal/desktop/frontend/src/tokens/nerd-font/font.woff2"}, wantJobs("browser", "go", "headless", "deb", "macos")},
		{"share page", []string{"internal/desktop/frontend/src/share/main.js"}, wantJobs(all7...)},
		{"vite share config", []string{"internal/desktop/frontend/vite.share.config.js"}, wantJobs(all7...)},
		{"frontend ui", []string{"internal/desktop/frontend/src/App.svelte"}, wantJobs("browser", "go")},
		{"test-race script", []string{"build/test-race.sh"}, wantJobs("go")},
		{"headless script", []string{"build/linux/verify-headless.sh"}, wantJobs("headless")},
		{"verify-service script", []string{"build/linux/verify-service.sh"}, wantJobs("service", "go")},
		{"startagent", []string{"build/linux/startagent/main.go"}, wantJobs("service", "go")},
		{"deb package", []string{"build/linux/package.sh"}, wantJobs("deb")},
		{"deb verify", []string{"build/linux/verify.sh"}, wantJobs("deb")},
		{"desktop entry", []string{"build/linux/qrouton.desktop"}, wantJobs("deb")},
		{"upgrade sandbox", []string{"build/linux/upgrade-sandbox.sh"}, wantJobs("go", "gpui")},
		{"gpui boundary", []string{"build/gpui-boundary.sh"}, wantJobs("go", "gpui")},
		{"macos script", []string{"build/macos/package.sh"}, wantJobs("macos", "go")},
		{"cask", []string{"Casks/qrouton.rb"}, wantJobs("macos")},
		{"eval", []string{"eval/scenarios/basic.yaml"}, wantJobs("go", "macos")},
		{"prompts go", []string{"prompts/stamp.go"}, wantJobs(all7...)},
		{"prompts text", []string{"prompts/system.md"}, wantJobs(goFam...)},
		{"bound go package", []string{"internal/core/core.go"}, wantJobs(all7...)},
		{"bound bridge", []string{"internal/desktop/bridge/gen.go"}, wantJobs(all7...)},
		{"non-bound go package", []string{"internal/link/link.go"}, wantJobs(goFam...)},
		{"root go file", []string{"main.go"}, wantJobs(goFam...)},
		{"cmd go file", []string{"cmd/agent/main.go"}, wantJobs(goFam...)},
		{"makefile infra", []string{"Makefile"}, wantJobs(all7...)},
		{"ci workflow infra", []string{".github/workflows/ci.yml"}, wantJobs(all7...)},
		{"action infra", []string{".github/actions/setup-linux/action.yml"}, wantJobs(all7...)},
		{"unknown top-level fail-open", []string{"newdir/file.txt"}, wantJobs(all7...)},
		{"empty input fail-open", nil, wantJobs(all7...)},
		{"multi-path union", []string{"desktop/src/main.rs", "build/linux/package.sh"}, wantJobs("gpui", "deb")},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			got := classifyPaths(t, tc.paths...)
			for job, want := range tc.want {
				if got[job] != want {
					t.Errorf("paths=%v job=%s: got %s, want %s", tc.paths, job, got[job], want)
				}
			}
			if len(got) != len(tc.want) {
				t.Errorf("paths=%v: got %d keys (%v), want %d", tc.paths, len(got), got, len(tc.want))
			}
		})
	}
}

// Pins build/ci-changes.sh to Makefile BOUND so a new bound package cannot silently skip browser tests.
func TestCIChangesMatchesMakefileBound(t *testing.T) {
	data, err := os.ReadFile(filepath.Join("..", "Makefile"))
	if err != nil {
		t.Fatal(err)
	}
	var boundLine string
	for _, line := range strings.Split(string(data), "\n") {
		if strings.HasPrefix(line, "BOUND") && strings.Contains(line, ":=") {
			boundLine = line
			break
		}
	}
	if boundLine == "" {
		t.Fatal("Makefile BOUND line not found")
	}
	start := strings.Index(boundLine, "$(wildcard ")
	end := strings.LastIndex(boundLine, ")")
	if start == -1 || end <= start {
		t.Fatalf("unexpected BOUND format: %s", boundLine)
	}
	patterns := strings.Fields(boundLine[start+len("$(wildcard ") : end])
	if len(patterns) == 0 {
		t.Fatal("no BOUND patterns parsed")
	}
	for _, pat := range patterns {
		sample := strings.ReplaceAll(pat, "*.go", "probe.go")
		got := classifyPaths(t, sample)
		if got["browser"] != "true" {
			t.Errorf("BOUND pattern %q (sample %q) did not trigger browser=true: %v", pat, sample, got)
		}
	}
}

func TestCIChangesGitDiffWithDevNullStdin(t *testing.T) {
	script, err := filepath.Abs("ci-changes.sh")
	if err != nil {
		t.Fatal(err)
	}
	repo := t.TempDir()
	runGit := func(args ...string) {
		t.Helper()
		cmd := exec.Command("git", args...)
		cmd.Dir = repo
		cmd.Env = append(os.Environ(),
			"GIT_AUTHOR_NAME=test", "GIT_AUTHOR_EMAIL=test@example.com",
			"GIT_COMMITTER_NAME=test", "GIT_COMMITTER_EMAIL=test@example.com",
		)
		if out, err := cmd.CombinedOutput(); err != nil {
			t.Fatalf("git %v failed: %v\n%s", args, err, out)
		}
	}
	runGit("init", "-b", "main")
	if err := os.WriteFile(filepath.Join(repo, "README.md"), []byte("one\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	runGit("add", "README.md")
	runGit("commit", "-m", "base")
	if err := os.WriteFile(filepath.Join(repo, "README.md"), []byte("two\n"), 0o644); err != nil {
		t.Fatal(err)
	}
	runGit("add", "README.md")
	runGit("commit", "-m", "docs change")

	cmd := exec.Command("bash", script)
	cmd.Dir = repo
	cmd.Stdin = nil
	var out, stderr bytes.Buffer
	cmd.Stdout = &out
	cmd.Stderr = &stderr
	if err := cmd.Run(); err != nil {
		t.Fatalf("ci-changes.sh failed: %v\n%s", err, stderr.String())
	}
	for _, line := range strings.Split(strings.TrimSpace(out.String()), "\n") {
		k, v, ok := strings.Cut(line, "=")
		if !ok {
			t.Fatalf("malformed output line %q", line)
		}
		if v != "false" {
			t.Errorf("docs-only commit with /dev/null stdin set %s=%s, want false", k, v)
		}
	}
}
