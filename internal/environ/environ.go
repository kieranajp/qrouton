// Package environ is the environment that agents, shells and tools started from
// now on inherit. It is the process's own until a daemon takes a newer one.
package environ

import (
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strings"
	"sync"
)

const pathVar = "PATH"

var (
	mu sync.Mutex
	// held replaces the process environment rather than rewriting it, which C code
	// on another thread may be reading.
	held []string
	from *source
)

// Use makes env what everything started later inherits, and releases whoever
// was waiting for a Resolver to supply one.
func Use(env []string) {
	mu.Lock()
	defer mu.Unlock()
	held = slices.Clone(env)
	if held == nil {
		held = []string{}
	}
	from.supersede()
}

// Reset goes back to the process's own environment.
func Reset() {
	mu.Lock()
	defer mu.Unlock()
	from.supersede()
	held, from = nil, nil
}

// Now is the environment in use, without waiting for a better one.
func Now() []string {
	env, _ := current()
	return env
}

// current also reports whether the environment is still the process's own.
func current() (env []string, own bool) {
	mu.Lock()
	defer mu.Unlock()
	if held == nil {
		return os.Environ(), true
	}
	return slices.Clone(held), false
}

// awaited is current once a Resolver that has yet to answer has done so.
func awaited(ctx context.Context) (env []string, own bool) {
	_ = await(ctx, firstAnswer)
	return current()
}

// Environ is what a program started now should inherit. Like every lookup here
// but Now, it first waits for a Resolver that has yet to answer.
func Environ() []string {
	env, _ := awaited(context.Background())
	return env
}

func Getenv(name string) string {
	env, own := awaited(context.Background())
	if own {
		return os.Getenv(name)
	}
	value, _ := Lookup(env, name)
	return value
}

// LookPath is exec.LookPath over this environment's PATH.
func LookPath(name string) (string, error) {
	env, own := awaited(context.Background())
	return lookPath(env, own, name)
}

func lookPath(env []string, own bool, name string) (string, error) {
	if own || strings.Contains(name, string(filepath.Separator)) {
		return exec.LookPath(name)
	}
	path, _ := Lookup(env, pathVar)
	for _, dir := range filepath.SplitList(path) {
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
	env, own := awaited(ctx)
	cmd := exec.CommandContext(ctx, name, args...)
	if path, err := lookPath(env, own, name); err == nil {
		cmd.Path, cmd.Err = path, nil
	}
	cmd.Env = env
	return cmd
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
