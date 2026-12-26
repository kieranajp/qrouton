package launch

import (
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"strings"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/workbench"
)

// The handle and the editor reach the MCP child only through the supervisor's
// argv, so a missing or misspelled flag here is a tool call that fails much
// later, at the agent's first window.
func TestLaunchReturnsTheSupervisorArgvAndEditorEnvironment(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("CODEX_HOME", t.TempDir())
	dir := t.TempDir()
	runner := Runner{ID: "codex", Command: []string{"codex"}}
	editor := EditorCommand{Argv: []string{"vi"}}
	socket := "/tmp/qrouton/501/deadbeef.sock"

	argv, env, err := Launch(dir, runner, "/bin/qrouton", socket, editor, false)
	if err != nil {
		t.Fatal(err)
	}
	joined := strings.Join(argv, " ")
	for _, want := range []string{"/bin/qrouton internal agent", "--session-root " + dir, "--runner codex", "--workbench-json", "--editor-json"} {
		if !strings.Contains(joined, want) {
			t.Fatalf("supervisor argv %q missing %q", joined, want)
		}
	}
	if strings.Contains(joined, "--mux-json") {
		t.Fatalf("supervisor argv still spells the handle flag the old way: %q", joined)
	}
	if strings.Contains(joined, "--resume") {
		t.Fatalf("fresh launch asked the supervisor to resume: %q", joined)
	}
	handle, err := workbench.ParseHandle(argv[flagValue(argv, "--workbench-json")])
	if err != nil {
		t.Fatal(err)
	}
	if handle.Socket != socket || handle.SessionRoot != dir {
		t.Fatalf("handle = %#v, want the socket %q rooted at %q", handle, socket, dir)
	}
	if !contains(env, EditorEnvVar+"="+editor.Marshal()) {
		t.Fatalf("environment does not carry the resolved editor: %v", env)
	}
}

func TestLaunchAsksTheSupervisorToResume(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("CODEX_HOME", t.TempDir())
	argv, _, err := Launch(t.TempDir(), Runner{ID: "codex", Command: []string{"codex"}}, "/bin/qrouton",
		"/tmp/qrouton/501/deadbeef.sock", EditorCommand{Argv: []string{"vi"}}, true)
	if err != nil {
		t.Fatal(err)
	}
	if !contains(argv, "--resume") {
		t.Fatalf("resumed launch lacks --resume: %v", argv)
	}
}

// The launcher stamps the zero editor when it could not resolve one, and the
// supervisor it stamps for reads that as having no editor rather than as a
// broken argument.
func TestLaunchStampsAnAbsentEditorTheSupervisorCanRead(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("CODEX_HOME", t.TempDir())
	argv, env, err := Launch(t.TempDir(), Runner{ID: "codex", Command: []string{"codex"}}, "/bin/qrouton",
		"/tmp/qrouton/501/deadbeef.sock", EditorCommand{}, false)
	if err != nil {
		t.Fatal(err)
	}
	stamped := argv[flagValue(argv, editorJSONFlag)]
	editor, err := ParseEditor(stamped)
	if err != nil {
		t.Fatalf("the supervisor cannot read the stamped editor %q: %v", stamped, err)
	}
	if len(editor.Argv) != 0 {
		t.Fatalf("stamped editor = %#v, want none", editor)
	}
	if !contains(env, EditorEnvVar+"="+stamped) {
		t.Fatalf("environment does not carry the absent editor: %v", env)
	}
}

func TestShellArgvRootsTheShellInTheSession(t *testing.T) {
	if joined := strings.Join(ShellArgv("/bin/qrouton", "/sessions/octopus"), " "); joined != "/bin/qrouton internal shell --session-root /sessions/octopus" {
		t.Fatalf("shell argv = %q", joined)
	}
}

// A cleaned path would name the wrong directory for a session whose root came
// through a symlink, and quoting it is a directory Finder cannot find.
func TestRevealArgvSelectsTheDirectoryVerbatim(t *testing.T) {
	dir := "/sessions/octopus/../octopus/"
	if got := revealArgv("darwin", dir); !reflect.DeepEqual(got, []string{"open", "-R", dir}) {
		t.Fatalf("darwin reveal argv = %q, want open -R %q", got, dir)
	}
	if got := revealArgv("windows", dir); !reflect.DeepEqual(got, []string{"rundll32", "url.dll,FileProtocolHandler", dir}) {
		t.Errorf("windows reveal = %q", got)
	}
	if got := revealArgv("linux", dir); !reflect.DeepEqual(got, []string{"xdg-open", dir}) {
		t.Fatalf("linux reveal argv = %q, want xdg-open %q", got, dir)
	}
}

func TestOpenTextArgvUsesTheTextEditorOnMacAndXdgOpenElsewhere(t *testing.T) {
	path := "/home/me/.config/qrouton/config.json"
	if got := openTextArgv("darwin", path); !reflect.DeepEqual(got, []string{"open", "-t", path}) {
		t.Fatalf("darwin argv = %q", got)
	}
	if got := openTextArgv("windows", path); !reflect.DeepEqual(got, []string{"notepad", path}) {
		t.Errorf("windows open text = %q", got)
	}
	if got := openTextArgv("linux", path); !reflect.DeepEqual(got, []string{"xdg-open", path}) {
		t.Fatalf("linux argv = %q", got)
	}
}

func flagValue(argv []string, flag string) int {
	for i, arg := range argv {
		if arg == flag && i+1 < len(argv) {
			return i + 1
		}
	}
	return 0
}

func contains(items []string, want string) bool {
	for _, item := range items {
		if item == want {
			return true
		}
	}
	return false
}

func TestWriteSupportStampsNotifyScript(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("CODEX_HOME", t.TempDir())
	dir := t.TempDir()
	if err := writeSupport(dir); err != nil {
		t.Fatal(err)
	}
	info, err := os.Stat(filepath.Join(dir, ".qrouton", "notify.sh"))
	if err != nil {
		t.Fatal("notify script missing:", err)
	}
	if info.Mode().Perm()&0o100 == 0 {
		t.Fatal("notify script is not executable")
	}
	if !strings.Contains(notifyScript, "afplay") || !strings.Contains(notifyScript, `printf '\a'`) {
		t.Fatal("notify script lacks a player and bell fallback")
	}
}

// Catches a sound that needs the session's copy of the script.
func TestChimeArgvPlaysWithNoScriptOnDisk(t *testing.T) {
	bin, rung := t.TempDir(), filepath.Join(t.TempDir(), "rung")
	stubCommand(t, bin, "powershell.exe", `: >`+rung)
	argv := ChimeArgv()
	cmd := exec.Command(argv[0], argv[1:]...)
	cmd.Dir, cmd.Env = t.TempDir(), []string{"PATH=" + bin}
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("the chime failed: %v\n%s", err, out)
	}
	for deadline := time.Now().Add(5 * time.Second); ; time.Sleep(5 * time.Millisecond) {
		if _, err := os.Stat(rung); err == nil {
			return
		}
		if time.Now().After(deadline) {
			t.Fatal("no player rang")
		}
	}
}
