package shellenv

import (
	"os"
	"path/filepath"
	"testing"
)

// accounts are the two places that name the account's shell.
func accounts() (getent, passwd string) {
	if !testing.Testing() {
		return getentName, passwdPath
	}
	if fake := os.Getenv(FakeAccountsEnvVar); filepath.IsAbs(fake) {
		return filepath.Join(fake, getentName), filepath.Join(fake, getentTable)
	}
	panic("this test would run the user's own shell; run its package through testenv")
}
