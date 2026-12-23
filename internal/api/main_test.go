package api

import (
	"fmt"
	"os"
	"testing"

	"github.com/kieranajp/qrouton/internal/testenv"
)

func TestMain(m *testing.M) {
	os.Exit(func() int {
		home, err := os.MkdirTemp("", "qrouton-api-test")
		if err != nil {
			fmt.Fprintln(os.Stderr, err)
			return 1
		}
		defer os.RemoveAll(home)
		os.Setenv("HOME", home)
		return testenv.Main(m)
	}())
}
