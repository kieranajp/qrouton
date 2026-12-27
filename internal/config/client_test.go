package config

import (
	"os"
	"slices"
	"strings"
	"testing"
)

// Catches a host list out of order, one a broken file takes down with it, and
// a build that drops settings it does not know.
func TestMachineHostsAreRemembered(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	want := func(hosts ...string) {
		t.Helper()
		if got := RecentHosts(); !slices.Equal(got, hosts) {
			t.Fatalf("hosts = %q, want %q", got, hosts)
		}
	}
	do := func(err error) {
		t.Helper()
		if err != nil {
			t.Fatal(err)
		}
	}
	want()
	do(RememberHost("forge"))
	do(RememberHost("vm"))
	want("vm", "forge")
	do(RememberHost("forge"))
	want("forge", "vm")
	do(ForgetHost("forge"))
	want("vm")
	if info, err := os.Stat(clientPath()); err != nil || info.Mode().Perm() != 0o600 {
		t.Fatalf("client.json is %v, %v", info, err)
	}

	do(os.WriteFile(clientPath(), []byte(`{"later": {"kept": true}, "hosts": ["vm"]}`), 0o600))
	do(RememberHost("forge"))
	if body, _ := os.ReadFile(clientPath()); !strings.Contains(string(body), `"kept": true`) {
		t.Fatalf("a later build's setting was dropped: %s", body)
	}
	do(os.WriteFile(clientPath(), []byte("{"), 0o600))
	want()
	do(RememberHost("vm"))
	want("vm")
}
