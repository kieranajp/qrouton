// Package environ is the environment that agents, shells and tools started from
// now on inherit. It is the process's own until a daemon takes a newer one.
package environ

import (
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync/atomic"
)

const pathVar = "PATH"

// held replaces the process environment rather than rewriting it, which C code
// on another thread may be reading.
var held atomic.Pointer[[]string]

// Use makes env what everything started later inherits.
func Use(env []string) {
	own := slices.Clone(env)
	held.Store(&own)
}

// Reset goes back to the process's own environment.
func Reset() { held.Store(nil) }

func Environ() []string {
	if env := held.Load(); env != nil {
		return slices.Clone(*env)
	}
	return os.Environ()
}

func Getenv(name string) string {
	env := held.Load()
	if env == nil {
		return os.Getenv(name)
	}
	value, _ := Lookup(*env, name)
	return value
}

// LookPath is exec.LookPath over this environment's PATH.
func LookPath(name string) (string, error) {
	if held.Load() == nil || strings.Contains(name, string(filepath.Separator)) {
		return exec.LookPath(name)
	}
	for _, dir := range filepath.SplitList(Getenv(pathVar)) {
		if !filepath.IsAbs(dir) {
			continue
		}
		if path, err := exec.LookPath(filepath.Join(dir, name)); err == nil {
			return path, nil
		} else if !errors.Is(err, os.ErrNotExist) && !errors.Is(err, os.ErrPermission) {
			return "", err
		}
	}
	return "", &exec.Error{Name: name, Err: exec.ErrNotFound}
}

// Without drops every entry for the named variables.
func Without(env []string, names ...string) []string {
	return slices.DeleteFunc(slices.Clone(env), func(entry string) bool {
		name, _, _ := strings.Cut(entry, "=")
		return slices.Contains(names, name)
	})
}

// Lookup reads env as a process would, where the last entry for a name wins.
func Lookup(env []string, name string) (string, bool) {
	for _, entry := range slices.Backward(env) {
		if key, value, _ := strings.Cut(entry, "="); key == name {
			return value, true
		}
	}
	return "", false
}
