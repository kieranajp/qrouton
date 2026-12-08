package config

import (
	"errors"
	"os"
	"path/filepath"
	"syscall"
	"testing"
	"time"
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

// Catches a token path that is not a plain file blocking the launch, as a
// FIFO would on open, or being followed somewhere else.
func TestABrowserTokenPathThatIsNoPlainFileIsRefused(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	if err := os.MkdirAll(filepath.Dir(BrowserTokenPath()), 0o700); err != nil {
		t.Fatal(err)
	}
	if err := syscall.Mkfifo(BrowserTokenPath(), 0o600); err != nil {
		t.Fatal(err)
	}
	read := make(chan error, 1)
	go func() {
		_, err := BrowserToken()
		read <- err
	}()
	select {
	case err := <-read:
		if !errors.Is(err, ErrBrowserTokenMode) {
			t.Fatalf("a FIFO token path = %v", err)
		}
	case <-time.After(5 * time.Second):
		if writer, err := os.OpenFile(BrowserTokenPath(), os.O_WRONLY, 0); err == nil {
			_ = writer.Close()
		}
		<-read
		t.Fatal("reading a FIFO token path blocked")
	}
	if err := os.Remove(BrowserTokenPath()); err != nil {
		t.Fatal(err)
	}
	target := filepath.Join(t.TempDir(), "elsewhere")
	if err := os.WriteFile(target, []byte("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(target, BrowserTokenPath()); err != nil {
		t.Fatal(err)
	}
	if _, err := BrowserToken(); !errors.Is(err, ErrBrowserTokenMode) {
		t.Fatalf("a symlinked token path = %v", err)
	}
}
