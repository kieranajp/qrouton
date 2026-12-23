// Package environ is the environment that agents, shells and tools started from
// now on inherit. It is the process's own until a daemon takes a newer one.
package environ

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"slices"
	"strings"
	"sync/atomic"
)

const (
	pathVar   = "PATH"
	windowsOS = "windows"
)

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
	if held.Load() == nil || filepath.Base(name) != name {
		return exec.LookPath(name)
	}
	for _, dir := range filepath.SplitList(Getenv(pathVar)) {
		if !filepath.IsAbs(dir) {
			continue
		}
		if path, err := exec.LookPath(filepath.Join(dir, name)); err == nil {
			return path, nil
		}
	}
	return "", &exec.Error{Name: name, Err: exec.ErrNotFound}
}

// Command is a cmd that is found on this environment's PATH and runs in it.
func Command(ctx context.Context, name string, args ...string) *exec.Cmd {
	cmd := exec.CommandContext(ctx, name, args...)
	if path, err := LookPath(name); err == nil {
		cmd.Path, cmd.Err = path, nil
	}
	cmd.Env = Environ()
	return cmd
}

// Without drops every entry for the named variables.
func Without(env []string, names ...string) []string {
	return slices.DeleteFunc(slices.Clone(env), func(entry string) bool {
		name, _, _ := strings.Cut(entry, "=")
		return slices.ContainsFunc(names, func(dropped string) bool { return sameName(name, dropped) })
	})
}

// sameName folds case on Windows, whose PATH is usually spelled Path.
func sameName(a, b string) bool {
	return a == b || runtime.GOOS == windowsOS && strings.EqualFold(a, b)
}

// Lookup reads env as a process would, where the last entry for a name wins.
func Lookup(env []string, name string) (string, bool) {
	for _, entry := range slices.Backward(env) {
		if key, value, _ := strings.Cut(entry, "="); sameName(key, name) {
			return value, true
		}
	}
	return "", false
}
