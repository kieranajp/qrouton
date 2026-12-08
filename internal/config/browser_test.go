package config

import (
	"errors"
	"os"
	"path/filepath"
	"testing"
)

// Catches a token file whose contents would let a request with no token or a
// guessable one through, such as an empty file matching an empty header.
func TestABrowserTokenFileHoldingNoRealTokenIsRefused(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	if err := os.MkdirAll(filepath.Dir(BrowserTokenPath()), 0o700); err != nil {
		t.Fatal(err)
	}
	for _, held := range []string{"", "\n", "secret", "0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF0123456789ABCDEF"} {
		if err := os.WriteFile(BrowserTokenPath(), []byte(held), 0o600); err != nil {
			t.Fatal(err)
		}
		if token, err := BrowserToken(); !errors.Is(err, ErrBrowserTokenInvalid) || token != "" {
			t.Fatalf("a token file holding %q = %q, %v", held, token, err)
		}
	}
	valid := "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
	if err := os.WriteFile(BrowserTokenPath(), []byte(valid+"\n"), 0o600); err != nil {
		t.Fatal(err)
	}
	if token, err := BrowserToken(); err != nil || token != valid {
		t.Fatalf("a valid token with a newline = %q, %v", token, err)
	}
}
