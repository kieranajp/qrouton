package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/link"
	"github.com/kieranajp/qrouton/internal/remote"
	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/urfave/cli/v2"
)

// exitDaemonStopped tells a window that the user stopped the daemon, so it must
// not ask for another.
const exitDaemonStopped = 3

// companionWait leaves the rest of a startup check its time.
const companionWait = 5 * time.Second

// resolvedLauncher is this program with no symlink in its path. The window finds
// it again by that path, which holds after an upgrade puts another build there.
func resolvedLauncher() (string, error) {
	launcher, err := os.Executable()
	if err != nil {
		return "", err
	}
	return filepath.EvalSymlinks(launcher)
}

// windowFor is where the window of the launcher at this resolved path belongs:
// beside it, as in a checkout or a macOS app, or else in lib, off PATH.
func windowFor(launcher string) string {
	beside := filepath.Join(filepath.Dir(launcher), windowName)
	if _, err := os.Lstat(beside); err == nil {
		return beside
	}
	return filepath.Join(filepath.Dir(filepath.Dir(launcher)), "lib", appName, windowName)
}

func windowBinary() (string, error) {
	launcher, err := resolvedLauncher()
	if err != nil {
		return "", err
	}
	bin := windowFor(launcher)
	info, err := os.Lstat(bin)
	if errors.Is(err, os.ErrNotExist) {
		return "", errWindowMissing
	}
	if err != nil || !info.Mode().IsRegular() || info.Mode().Perm()&0o111 == 0 || info.Mode().Perm()&0o022 != 0 {
		return "", errWindowBinary
	}
	if uid := info.Sys().(*syscall.Stat_t).Uid; uid != 0 && uid != uint32(os.Getuid()) {
		return "", errWindowBinary
	}
	return bin, nil
}

// companionAgrees reports whether the window installed with this program, if there
// is one, is of the same build.
func companionAgrees(ctx context.Context) bool {
	bin, err := windowBinary()
	if err != nil {
		return errors.Is(err, errWindowMissing)
	}
	ctx, cancel := context.WithTimeout(ctx, companionWait)
	defer cancel()
	cmd := exec.CommandContext(ctx, bin, windowBuildFlag)
	cmd.WaitDelay = closingInterval
	out, err := cmd.Output()
	var desktop checkAnswer
	if err != nil || json.Unmarshal(out, &desktop) != nil || desktop.Protocol != api.ProtocolVersion {
		return false
	}
	own := api.Build(version)
	// A changed checkout adds a digest to this program's build alone.
	return desktop.Build != "" && (own == desktop.Build || version == "" && strings.HasPrefix(own, desktop.Build+"-"))
}

func configureDesktop(app *cli.App) {
	app.Flags = append(app.Flags,
		&cli.BoolFlag{Name: windowEndpointFlag, Hidden: true},
		&cli.BoolFlag{Name: windowReviveFlag, Hidden: true},
		&cli.StringFlag{Name: hostFlag, Hidden: true},
		&cli.StringFlag{Name: sessionFlag, Hidden: true},
		&cli.StringFlag{Name: noticeFlag, Hidden: true},
	)
	app.Before = validateDesktop
}

func validateDesktop(c *cli.Context) error {
	revive := c.Bool(windowReviveFlag)
	if !revive {
		// Set when a window runs this to change machine, which is not a terminal's launch.
		_ = os.Unsetenv(launch.InteractiveEnvVar)
	}
	if revive || c.Bool(windowEndpointFlag) {
		if c.NArg() != 0 || c.NumFlags() != 1 {
			return errWindowResolve
		}
		return nil
	}
	if c.IsSet(hostFlag) {
		if c.NArg() != 0 || c.NumFlags() != 1 {
			return errWindowHost
		}
		if !remote.Named(c.String(hostFlag)) {
			return remote.ErrNoHost
		}
	}
	return nil
}

func openDesktop(c *cli.Context) error {
	if c.Bool(windowEndpointFlag) {
		return resolveWindowEndpoint()
	}
	if c.Bool(windowReviveFlag) {
		return reviveWindow(c.Context)
	}
	bin, err := windowBinary()
	if err != nil {
		return err
	}
	if host := c.String(hostFlag); host != "" {
		return openRemoteWindow(c.Context, bin, host)
	}
	return launchDesktop(c, func(window launch.WorkbenchSpec, env []string) error {
		window.Session = c.String(sessionFlag)
		if notice := c.String(noticeFlag); notice != "" {
			window.Notices = append(window.Notices, notice)
		}
		return openLocalWindow(c.Context, bin, window, env)
	})
}

func openLocalWindow(ctx context.Context, bin string, window launch.WorkbenchSpec, env []string) error {
	d := workbench.Discover()
	if d.Socket != window.Socket || d.GRPC == "" {
		return errWindowAbsent
	}
	if err := d.ValidateSockets(); err != nil {
		return err
	}
	return openWindow(ctx, bin, window, env)
}

func resolveWindowEndpoint() error {
	if err := workbench.ValidateSocketDirectory(); err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return errWindowAbsent
		}
		return err
	}
	return workbench.WithLaunchLock(func() error {
		d := workbench.Discover()
		if d.Legacy || d.Socket != "" && d.GRPC == "" {
			return errWindowLegacy
		}
		if d.Socket == "" {
			return errWindowAbsent
		}
		if err := d.ValidateSockets(); err != nil {
			return err
		}
		_, err := fmt.Fprint(os.Stdout, d.GRPC)
		return err
	})
}

// reviveWindow prints the endpoint of the daemon a window may use in place of the
// one it lost, starting that daemon if none is running.
func reviveWindow(ctx context.Context) error {
	interactive := os.Getenv(launch.InteractiveEnvVar) != ""
	_ = os.Unsetenv(launch.InteractiveEnvVar)
	bin, err := os.Executable()
	if err != nil {
		return err
	}
	spec := launch.WorkbenchSpec{Scoped: userscope.Available(), Interactive: interactive}
	if _, err := (workbenchPorts{bin: bin, spec: spec, env: os.Environ()}).Revive(ctx); err != nil {
		if errors.Is(err, api.ErrWorkbenchStopped) {
			return &exitError{exitDaemonStopped, err}
		}
		return err
	}
	return resolveWindowEndpoint()
}

func openWindow(ctx context.Context, bin string, spec launch.WorkbenchSpec, env []string) error {
	launcher, err := resolvedLauncher()
	if err != nil {
		return err
	}
	ctx, stop := untilInterrupted(ctx)
	defer stop()
	log := workbench.WindowLog(spec.Socket)
	if err := launch.DetachWindow(ctx, bin, launcher, workbench.GRPCPath(spec.Socket), spec, env, log); err != nil {
		return interrupted(err)
	}
	fmt.Fprintf(os.Stdout, openedFormat, appName, log, daemonLog(spec.Socket))
	return nil
}

// interrupted leaves nothing to say about a launch that was told to stop.
func interrupted(err error) error {
	if errors.Is(err, context.Canceled) {
		return cli.Exit("", exitOther)
	}
	return err
}

// openRemoteWindow touches no daemon here. The window holds the link for itself,
// but could ask nobody if this had to sign in for it first.
func openRemoteWindow(ctx context.Context, bin, host string) error {
	launcher, err := resolvedLauncher()
	if err != nil {
		return err
	}
	ctx, stop := untilInterrupted(ctx)
	defer stop()
	held, endpoint, err := link.JoinUp(ctx, host)
	if errors.Is(err, link.ErrDown) {
		return fmt.Errorf(notConnectedFormat, host, host)
	}
	if ctx.Err() != nil {
		return cli.Exit("", exitOther)
	}
	if err != nil {
		return err
	}
	defer held.Close()
	socket, err := workbench.NewSocketPath()
	if err != nil {
		return err
	}
	display, _ := findDisplay()
	spec, log := launch.WorkbenchSpec{Host: host, Socket: socket, Scoped: userscope.Available()}, workbench.WindowLog(socket)
	if err := launch.DetachWindow(ctx, bin, launcher, endpoint, spec, append(os.Environ(), display...), log); err != nil {
		return interrupted(err)
	}
	_ = config.RememberHost(host)
	fmt.Fprintf(os.Stdout, openedRemoteFormat, appName, host, log)
	return nil
}
