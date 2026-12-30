package launch

import (
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"reflect"
	"strings"
	"testing"

	"github.com/kieranajp/qrouton/internal/agentevent"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

// agyHooksAfter launches agy in session and answers where its hooks are and
// every definition there.
func agyHooksAfter(t *testing.T, session, bin string) (string, map[string]json.RawMessage) {
	t.Helper()
	if _, _, err := runnerLaunch(agyRunner(t), bin, session, EditorCommand{}, testHandle(), 1, false, ""); err != nil {
		t.Fatal(err)
	}
	path := filepath.Join(sessionpaths.AgyHome(session), agyConfigDirName, agyHooksName)
	raw, err := os.ReadFile(path)
	if err != nil {
		t.Fatal(err)
	}
	hooks := map[string]json.RawMessage{}
	_ = json.Unmarshal(raw, &hooks)
	return path, hooks
}

// Catches a launch that drops the user's own hooks, and one that brings back a
// hook they have since deleted.
func TestAgyKeepsTheUsersHooks(t *testing.T) {
	session := sessionWithOwnHome(t)
	users := filepath.Join(os.Getenv("HOME"), geminiDirName, agyConfigDirName, agyHooksName)
	lint := `{"PostToolUse":[{"hooks":[{"command":"./lint.sh"}],"matcher":"run_command"}]}`
	writeTree(t, map[string]string{users: `{"lint":` + lint + `,"gone":{"enabled":false}}`})

	_, hooks := agyHooksAfter(t, session, "/bin/qrouton")
	if len(hooks) != 3 || string(hooks["lint"]) != lint || hooks[agyHookEntry] == nil {
		t.Fatalf("hooks = %s", hooks)
	}
	writeTree(t, map[string]string{users: `{"lint":` + lint + `}`})
	if _, hooks = agyHooksAfter(t, session, "/bin/qrouton"); len(hooks) != 2 || hooks["gone"] != nil {
		t.Fatalf("after deleting one, hooks = %s", hooks)
	}
}

// Catches qrouton's entry replacing one of the user's that has the same name.
func TestAgyKeepsAUsersHookNamedLikeOurs(t *testing.T) {
	session := sessionWithOwnHome(t)
	users := filepath.Join(os.Getenv("HOME"), geminiDirName, agyConfigDirName, agyHooksName)
	lint := `{"PostToolUse":[{"hooks":[{"command":"./lint.sh"}],"matcher":"run_command"}]}`
	writeTree(t, map[string]string{users: `{"` + agyHookEntry + `":` + lint + `,"` + agyHookEntry + `-2":` + lint + `}`})
	for range 2 {
		_, hooks := agyHooksAfter(t, session, "/bin/qrouton")
		ours := map[string]json.RawMessage{}
		if err := json.Unmarshal(hooks[agyHookEntry+"-3"], &ours); err != nil || len(ours) != len(agyHooks) {
			t.Fatalf("ours = %s, %v", hooks, err)
		}
		if len(hooks) != 3 || string(hooks[agyHookEntry]) != lint || string(hooks[agyHookEntry+"-2"]) != lint {
			t.Fatalf("hooks = %s", hooks)
		}
	}
}

// Catches a write into the user's own ~/.gemini through the link an earlier
// release left in the session.
func TestAgyReplacesALinkedHooksFile(t *testing.T) {
	for name, body := range map[string]string{"readable": `{"lint":{}}`, "commented": "// mine\n{}", "null": "null"} {
		t.Run(name, func(t *testing.T) {
			session := sessionWithOwnHome(t)
			gemini := filepath.Join(os.Getenv("HOME"), geminiDirName)
			users := filepath.Join(gemini, agyConfigDirName, agyHooksName)
			link := filepath.Join(sessionpaths.AgyHome(session), agyConfigDirName, agyHooksName)
			writeTree(t, map[string]string{users: body})
			if err := os.MkdirAll(filepath.Dir(link), 0o755); err != nil {
				t.Fatal(err)
			}
			if err := os.Symlink(users, link); err != nil {
				t.Fatal(err)
			}
			before := readTree(t, gemini)
			// The second launch finds what the first one left.
			for range 2 {
				_, hooks := agyHooksAfter(t, session, "/bin/qrouton")
				if after := readTree(t, gemini); !reflect.DeepEqual(after, before) {
					t.Fatalf("the user's tree went from %v to %v", before, after)
				}
				if unreadable := name == "commented"; isLink(t, link) != unreadable || (hooks[agyHookEntry] == nil) != unreadable {
					t.Fatalf("linked %v with hooks %s", isLink(t, link), hooks)
				}
			}
		})
	}
}

// Catches a hook that refuses a tool, or ends in an error, when qrouton is
// missing or fails.
func TestAgyHookAlwaysAllows(t *testing.T) {
	broken := filepath.Join(t.TempDir(), "it's broken")
	if err := os.WriteFile(broken, []byte("#!/bin/sh\necho noise; echo noise >&2; exit 3\n"), 0o755); err != nil {
		t.Fatal(err)
	}
	for _, bin := range []string{filepath.Join(t.TempDir(), "missing"), broken} {
		_, hooks := agyHooksAfter(t, sessionWithOwnHome(t), bin)
		type handler struct {
			Command string
			Timeout int
		}
		var events map[string][]struct {
			handler
			Matcher string
			Hooks   []handler
		}
		if err := json.Unmarshal(hooks[agyHookEntry], &events); err != nil || len(events) != len(agyHooks) {
			t.Fatalf("hooks = %s, %v", hooks, err)
		}
		for hook, groups := range events {
			run, want := groups[0].handler, "{}\n"
			if hook == agentevent.HookPreToolUse || hook == agentevent.HookPostToolUse {
				if groups[0].Matcher != "*" {
					t.Errorf("%s matches %q", hook, groups[0].Matcher)
				}
				run = groups[0].Hooks[0]
			}
			if hook == agentevent.HookPreToolUse || hook == agentevent.HookStop {
				want = `{"decision":"allow"}` + "\n"
			}
			cmd := exec.Command("sh", "-c", run.Command)
			cmd.Stdin = strings.NewReader(`{}`)
			if out, err := cmd.CombinedOutput(); err != nil || string(out) != want || run.Timeout != 3 {
				t.Errorf("%s with %s answered %q, %v in %ds", hook, bin, out, err, run.Timeout)
			}
		}
	}
}
