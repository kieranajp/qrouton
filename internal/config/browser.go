package config

import (
	"fmt"
	"io"
	"os"
	"path/filepath"
	"regexp"

	"github.com/kieranajp/qrouton/internal/atomicfile"
	"github.com/kieranajp/qrouton/internal/hostos"
	"github.com/kieranajp/qrouton/internal/randomid"
)

var browserTokenPattern = regexp.MustCompile(`^[0-9a-f]{64}$`)

// BrowserTokenPath is the secret a page must send to start a session, beside config.json.
func BrowserTokenPath() string {
	return filepath.Join(filepath.Dir(Path()), browserTokenFileName)
}

// BrowserToken reads the browser token, writing a new one when there is none.
// A file group or others can read is refused, since any process of theirs could
// start agents with it.
func BrowserToken() (string, error) {
	path := BrowserTokenPath()
	link, err := os.Lstat(path)
	if os.IsNotExist(err) {
		return newBrowserToken(path)
	}
	if err != nil {
		return "", err
	}
	if !link.Mode().IsRegular() {
		return "", fmt.Errorf("%w: %s has mode %v", ErrBrowserTokenMode, path, link.Mode())
	}
	f, err := os.Open(path)
	if err != nil {
		return "", err
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		return "", err
	}
	if !info.Mode().IsRegular() || (hostos.PrivateModes && info.Mode().Perm()&browserTokenForbiddenBits != 0) {
		return "", fmt.Errorf("%w: %s has mode %v (%#o)", ErrBrowserTokenMode, path, info.Mode(), info.Mode().Perm())
	}
	b, err := io.ReadAll(io.LimitReader(f, browserTokenReadLimit))
	if err != nil {
		return "", err
	}
	token := string(b)
	if len(token) > 0 && token[len(token)-1] == '\n' {
		token = token[:len(token)-1]
	}
	if !browserTokenPattern.MatchString(token) {
		return "", fmt.Errorf("%w: %s", ErrBrowserTokenInvalid, path)
	}
	return token, nil
}

func newBrowserToken(path string) (string, error) {
	token := randomid.Hex(browserTokenBytes)
	if err := os.MkdirAll(filepath.Dir(path), dirMode); err != nil {
		return "", err
	}
	if err := atomicfile.Replace(path, []byte(token), browserTokenFileMode); err != nil {
		return "", err
	}
	return token, nil
}
