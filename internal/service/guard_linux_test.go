package service

import (
	"os"
	"os/user"
	"strings"
	"testing"
)

func panics(t *testing.T, what string, fn func()) {
	t.Helper()
	defer func() {
		t.Helper()
		if recover() == nil {
			t.Errorf("%s did not panic", what)
		}
	}()
	fn()
}

// Catches a test that could start, stop or rewrite the developer's own service.
func TestNoTestReachesTheUsersSystemd(t *testing.T) {
	if fake := systemctl(); fake != os.Getenv(FakeSystemctlEnvVar) || strings.HasPrefix(fake, "/usr/") {
		t.Fatalf("tests run %s", fake)
	}
	for _, unfaked := range []string{"", "systemctl"} {
		t.Setenv(FakeSystemctlEnvVar, unfaked)
		panics(t, "an unfaked systemctl", func() { systemctl() })
		panics(t, "an unfaked command", func() { _, _ = command(t.Context(), "show") })
	}
	account, err := user.Current()
	if err != nil {
		t.Fatal(err)
	}
	t.Setenv("HOME", account.HomeDir)
	panics(t, "the user's own unit path", func() { _, _ = unitPath() })
}
