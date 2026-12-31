//go:build !headless

package main

import (
	"cmp"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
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

// defaultDesktop is the one to open when nobody names one.
const defaultDesktop = desktopGPUI

// exitDaemonStopped tells a window that the user stopped the daemon, so it must
// not ask for another.
const exitDaemonStopped = 3

// companionWait leaves the rest of a startup check its time.
const companionWait = 5 * time.Second

func gpuiBinary() (string, error) {
	launcher, err := os.Executable()
	if err != nil {
		return "", err
	}
	launcher, err = filepath.EvalSymlinks(launcher)
	if err != nil {
		return "", err
	}
	bin := filepath.Join(filepath.Dir(launcher), gpuiName)
	info, err := os.Lstat(bin)
	if errors.Is(err, os.ErrNotExist) {
		return "", errGPUIMissing
	}
	if err != nil || !info.Mode().IsRegular() || info.Mode().Perm()&0o111 == 0 || info.Mode().Perm()&0o022 != 0 {
		return "", errGPUIBinary
	}
	if uid := info.Sys().(*syscall.Stat_t).Uid; uid != 0 && uid != uint32(os.Getuid()) {
		return "", errGPUIBinary
	}
	return bin, nil
}

// companionAgrees reports whether the desktop beside this program, if there is
// one, is of the same build.
func companionAgrees(ctx context.Context) bool {
	bin, err := gpuiBinary()
	if err != nil {
		return errors.Is(err, errGPUIMissing)
	}
	ctx, cancel := context.WithTimeout(ctx, companionWait)
	defer cancel()
	cmd := exec.CommandContext(ctx, bin, gpuiBuildFlag)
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
		&cli.StringFlag{Name: desktopFlag, Usage: desktopFlagUsage, DefaultText: strconv.Quote(defaultDesktop)},
		&cli.BoolFlag{Name: gpuiEndpointFlag, Hidden: true},
		&cli.BoolFlag{Name: gpuiReviveFlag, Hidden: true},
		&cli.StringFlag{Name: hostFlag, Hidden: true},
		&cli.StringFlag{Name: sessionFlag, Hidden: true},
		&cli.StringFlag{Name: noticeFlag, Hidden: true},
	)
	app.Before = validateDesktop
}

func validateDesktop(c *cli.Context) error {
	revive := c.Bool(gpuiReviveFlag)
	if !revive {
		// Set when a window runs this to change machine, which is not a terminal's launch.
		_ = os.Unsetenv(launch.InteractiveEnvVar)
	}
	if revive || c.Bool(gpuiEndpointFlag) {
		if c.NArg() != 0 || c.NumFlags() != 1 {
			return errGPUIResolve
		}
		return nil
	}
	if c.IsSet(hostFlag) {
		if c.String(desktopFlag) != desktopGPUI || c.NArg() != 0 || c.NumFlags() != 2 {
			return errGPUIHost
		}
		if !remote.Named(c.String(hostFlag)) {
			return remote.ErrNoHost
		}
		return nil
	}
	if (c.IsSet(sessionFlag) || c.IsSet(noticeFlag)) && c.String(desktopFlag) != desktopGPUI {
		return errGPUISession
	}
	if !c.IsSet(desktopFlag) {
		return nil
	}
	switch c.String(desktopFlag) {
	case desktopWails:
		return nil
	case desktopGPUI:
		if c.NArg() != 0 || c.IsSet(workbenchSpecFlag) {
			return errGPUIUnsupported
		}
		return nil
	default:
		return errDesktop
	}
}

func openDesktop(c *cli.Context) error {
	if c.Bool(gpuiEndpointFlag) {
		return resolveGPUIEndpoint()
	}
	if c.Bool(gpuiReviveFlag) {
		return reviveGPUI(c.Context)
	}
	named := c.IsSet(desktopFlag)
	if cmp.Or(c.String(desktopFlag), defaultDesktop) != desktopGPUI {
		return launchDesktop(c, openWindow)
	}
	bin, unusable := gpuiBinary()
	if unusable != nil && named {
		return unusable
	}
	if host := c.String(hostFlag); host != "" {
		return openRemoteGPUI(c.Context, bin, host)
	}
	return launchDesktop(c, func(launcher string, window launch.WorkbenchSpec, env []string) error {
		window.Session = c.String(sessionFlag)
		if notice := c.String(noticeFlag); notice != "" {
			window.Notices = append(window.Notices, notice)
		}
		err := unusable
		if err == nil {
			err = openLocalGPUI(c.Context, bin, window, env)
		}
		if err == nil || named {
			return err
		}
		return fallBack(launcher, window, env, err)
	})
}

func openLocalGPUI(ctx context.Context, bin string, window launch.WorkbenchSpec, env []string) error {
	d := workbench.Discover()
	if d.Socket != window.Socket || d.GRPC == "" {
		return errGPUIAbsent
	}
	if err := d.ValidateSockets(); err != nil {
		return err
	}
	return openGPUI(ctx, bin, window, env)
}

// fallBack opens Wails if it could work where GPUI did not. Both would meet the
// same daemon, so its refusal is returned as it is.
func fallBack(launcher string, spec launch.WorkbenchSpec, env []string, reason error) error {
	if !slices.ContainsFunc([]error{errGPUIMissing, errGPUIBinary, launch.ErrCannotDraw, launch.ErrWorkbenchNotRun, launch.ErrWorkbenchExited, launch.ErrWorkbenchNotReady},
		func(cause error) bool { return errors.Is(reason, cause) }) {
		return reason
	}
	missing := errors.Is(reason, errGPUIMissing)
	notice := gpuiMissingNotice
	if !missing {
		notice = fmt.Sprintf(gpuiFailedFormat, strings.TrimSuffix(reason.Error(), "."))
	}
	if !spec.Interactive && !missing {
		spec.Notices = append(spec.Notices, notice)
	}
	if err := openWindow(launcher, spec, env); err != nil {
		return fmt.Errorf(bothDesktopsFailed, err, reason)
	}
	if spec.Interactive {
		fmt.Fprintln(os.Stderr, logPrefix, notice)
	}
	return nil
}

func resolveGPUIEndpoint() error {
	if err := workbench.ValidateSocketDirectory(); err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return errGPUIAbsent
		}
		return err
	}
	return workbench.WithLaunchLock(func() error {
		d := workbench.Discover()
		if d.Legacy || d.Socket != "" && d.GRPC == "" {
			return errGPUILegacy
		}
		if d.Socket == "" {
			return errGPUIAbsent
		}
		if err := d.ValidateSockets(); err != nil {
			return err
		}
		_, err := fmt.Fprint(os.Stdout, d.GRPC)
		return err
	})
}

// reviveGPUI prints the endpoint of the daemon a window may use in place of the
// one it lost, starting that daemon if none is running.
func reviveGPUI(ctx context.Context) error {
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
	return resolveGPUIEndpoint()
}

func openGPUI(ctx context.Context, bin string, spec launch.WorkbenchSpec, env []string) error {
	ctx, stop := untilInterrupted(ctx)
	defer stop()
	log := workbench.WindowLog(spec.Socket)
	if err := launch.DetachGPUI(ctx, bin, workbench.GRPCPath(spec.Socket), spec, env, log); err != nil {
		return interrupted(err)
	}
	fmt.Fprintf(os.Stdout, openedFormat, gpuiSubject, log, daemonLog(spec.Socket))
	return nil
}

// interrupted leaves nothing to say about a launch that was told to stop.
func interrupted(err error) error {
	if errors.Is(err, context.Canceled) {
		return cli.Exit("", exitOther)
	}
	return err
}

// openRemoteGPUI touches no daemon here. The window holds the link for itself,
// but could ask nobody if this had to sign in for it first.
func openRemoteGPUI(ctx context.Context, bin, host string) error {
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
	if err := launch.DetachGPUI(ctx, bin, endpoint, spec, append(os.Environ(), display...), log); err != nil {
		return interrupted(err)
	}
	_ = config.RememberHost(host)
	fmt.Fprintf(os.Stdout, openedRemoteFormat, gpuiSubject, host, log)
	return nil
}
