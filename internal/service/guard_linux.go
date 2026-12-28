package service

import (
	"os"
	"os/user"
	"path/filepath"
	"testing"
)

func systemctl() string {
	if !testing.Testing() {
		return systemctlName
	}
	if fake := os.Getenv(FakeSystemctlEnvVar); filepath.IsAbs(fake) {
		return fake
	}
	panic("this test would reach the user's own systemd; run its package through testenv")
}

// unitPath is under the home folder because systemd's own XDG_CONFIG_HOME may
// differ from this process's.
func unitPath() (string, error) {
	home, err := os.UserHomeDir()
	if err != nil {
		return "", err
	}
	if testing.Testing() {
		if account, err := user.Current(); err != nil || filepath.Clean(account.HomeDir) == filepath.Clean(home) {
			panic("this test would write to the user's own systemd units; set HOME")
		}
	}
	return filepath.Join(home, unitDir, unitName), nil
}
