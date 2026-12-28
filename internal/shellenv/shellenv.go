// Package shellenv finds the environment a terminal would have, for a daemon
// that nobody started from one. It never logs a value.
package shellenv

import (
	"cmp"
	"context"
	"errors"
	"log"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/randomid"
	"github.com/kieranajp/qrouton/internal/service"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// Resolve asks the account's own shell for its environment. helper is a command
// for that shell, which calls Send with the socket added as its last argument.
// With an error the answer is the environment the shell was given.
func Resolve(ctx context.Context, helper string) ([]string, error) {
	limited, cancel := context.WithTimeout(ctx, time.Duration(len(attempts))*attemptWait)
	defer cancel()
	base := managerEnvironment(limited)
	shell, err := loginShell(limited)
	if err != nil {
		if ctx.Err() == nil {
			log.Printf(noShellLogFormat, err)
		}
		return base, err
	}
	deadline, _ := limited.Deadline()
	for i, attempt := range attempts {
		// A slow search for the shell must not leave the last way no time at all.
		share := time.Until(deadline) / time.Duration(len(attempts)-i)
		var env []string
		if env, err = askWithin(limited, min(share, attemptWait), shell, attempt.flags, helper, base); err == nil {
			return env, nil
		}
		if ctx.Err() != nil {
			return base, ctx.Err()
		}
		log.Printf(failedLogFormat, shell, attempt.name, err)
	}
	log.Print(fallbackLogText)
	return base, err
}

// WithoutSystemd drops what systemd tells a service about itself.
func WithoutSystemd(env []string) []string { return environ.Without(env, systemdVars...) }

// managerEnvironment is what systemd would start a service with now, which a
// desktop adds to after login.
func managerEnvironment(ctx context.Context) []string {
	own := WithoutSystemd(os.Environ())
	env, err := service.Environment(ctx)
	if err != nil {
		return own
	}
	env = WithoutSystemd(env)
	for _, name := range accountVars {
		if _, found := environ.Lookup(env, name); found {
			continue
		}
		if value, found := environ.Lookup(own, name); found {
			env = append(env, name+"="+value)
		}
	}
	return env
}

// loginShell is the shell the account database names, since SHELL may be left
// over from another.
func loginShell(ctx context.Context) (string, error) {
	getent, passwd := accounts()
	ctx, cancel := context.WithTimeout(ctx, lookupWait)
	defer cancel()
	uid := strconv.Itoa(os.Getuid())
	cmd := exec.CommandContext(ctx, getent, getentTable, uid)
	cmd.WaitDelay = deliveryWait
	out, _ := cmd.Output()
	if shell, ok := shellOf(string(out), uid); ok {
		return shell, nil
	}
	out, err := os.ReadFile(passwd)
	if shell, ok := shellOf(string(out), uid); ok {
		return shell, nil
	}
	return "", errors.Join(ErrNoShell, err)
}

func shellOf(table, uid string) (string, bool) {
	for line := range strings.Lines(table) {
		fields := strings.Split(strings.TrimSpace(line), accountSep)
		if len(fields) <= accountShell || fields[accountID] != uid {
			continue
		}
		shell := cmp.Or(fields[accountShell], fallback)
		return shell, filepath.IsAbs(shell)
	}
	return "", false
}

func askWithin(ctx context.Context, limit time.Duration, shell string, flags []string, helper string, base []string) ([]string, error) {
	ctx, cancel := context.WithTimeout(ctx, limit)
	defer cancel()
	return ask(ctx, shell, flags, helper, base)
}

// ask runs the shell once, in a session of its own with no terminal, and ends
// all of that session if it takes too long.
func ask(ctx context.Context, shell string, flags []string, helper string, base []string) ([]string, error) {
	listener, answers, err := listen()
	if err != nil {
		return nil, err
	}
	defer listener.Close()

	cmd := exec.Command(shell, append(flags[:len(flags):len(flags)], helper+" '"+listener.Addr().String()+"'")...)
	cmd.Env = workbench.WithEnv(base, shellEnvVar, shell)
	_, termed := environ.Lookup(base, termEnvVar)
	if !termed {
		cmd.Env = workbench.WithEnv(cmd.Env, termEnvVar, noTerminal)
	}
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	if err := cmd.Start(); err != nil {
		return nil, err
	}
	// Each start of an agent can run the shell again, so nothing it leaves in the
	// background may stay. An ssh-agent has a session of its own.
	reaped := false
	defer func() { endSession(cmd.Process.Pid, reaped) }()
	ended := make(chan error, 1)
	go func() { ended <- cmd.Wait() }()

	var env []string
	select {
	case env = <-answers:
		select {
		case <-ended:
			reaped = true
		case <-time.After(leavingWait):
		}
	case err := <-ended:
		reaped = true
		select {
		case env = <-answers:
		case <-time.After(deliveryWait):
			return nil, cmp.Or(ctx.Err(), err, ErrNoAnswer)
		}
	case <-ctx.Done():
		return nil, ctx.Err()
	}
	env = environ.Without(env, shellVars...)
	if value, _ := environ.Lookup(env, termEnvVar); !termed && value == noTerminal {
		env = environ.Without(env, termEnvVar)
	}
	return env, nil
}

// endSession kills every process still in the session that leader began. Some
// shells give each command a group of its own, which a signal to the leader's
// group would miss. Once the leader is reaped its number may be another group's,
// so that signal is then only for a system with no list of processes.
func endSession(leader int, reaped bool) {
	if _, err := os.Stat(processes); err != nil || !reaped {
		_ = syscall.Kill(-leader, syscall.SIGKILL)
	}
	// One that is starting others as this looks can be missed the first time.
	for range sweeps {
		found := false
		entries, _ := os.ReadDir(processes)
		for _, entry := range entries {
			pid, err := strconv.Atoi(entry.Name())
			if err == nil && pid != leader && sessionOf(pid) == leader {
				found = true
				_ = syscall.Kill(pid, syscall.SIGKILL)
			}
		}
		if !found {
			return
		}
	}
}

func sessionOf(pid int) int {
	stat, err := os.ReadFile(filepath.Join(processes, strconv.Itoa(pid), "stat"))
	if err != nil {
		return 0
	}
	// The program's name comes in brackets and may hold any of the separators.
	fields := strings.Fields(string(stat[strings.LastIndexByte(string(stat), ')')+1:]))
	if len(fields) < 4 {
		return 0
	}
	session, _ := strconv.Atoi(fields[3])
	return session
}

// listen opens a socket for one answer. Only this account can reach it, since
// it is in the private socket folder.
func listen() (*net.UnixListener, <-chan []string, error) {
	dir, err := workbench.SocketDirectory()
	if err != nil {
		return nil, nil, err
	}
	forget(dir)
	path := filepath.Join(dir, randomid.Hex(tokenBytes)+socketSuffix)
	listener, err := net.ListenUnix("unix", &net.UnixAddr{Name: path, Net: "unix"})
	if err != nil {
		return nil, nil, err
	}
	if err := os.Chmod(path, socketMode); err != nil {
		_ = listener.Close()
		return nil, nil, err
	}
	answers := make(chan []string, 1)
	go func() {
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			go func() {
				defer conn.Close()
				_ = conn.SetDeadline(time.Now().Add(attemptWait))
				if env, err := receive(conn); err == nil {
					select {
					case answers <- env:
						_ = listener.Close()
					default:
					}
				}
			}()
		}
	}()
	return listener, answers, nil
}

// forget removes the sockets of daemons that were killed while they waited.
func forget(dir string) {
	old, _ := filepath.Glob(filepath.Join(dir, "*"+socketSuffix))
	for _, path := range old {
		if !workbench.Answered(path) {
			_ = os.Remove(path)
		}
	}
}
