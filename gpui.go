//go:build !headless

package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"syscall"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/link"
	"github.com/kieranajp/qrouton/internal/remote"
	"github.com/kieranajp/qrouton/internal/userscope"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/urfave/cli/v2"
)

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
	if err != nil || !info.Mode().IsRegular() || info.Mode().Perm()&0o111 == 0 || info.Mode().Perm()&0o022 != 0 {
		return "", errGPUIBinary
	}
	if uid := info.Sys().(*syscall.Stat_t).Uid; uid != 0 && uid != uint32(os.Getuid()) {
		return "", errGPUIBinary
	}
	return bin, nil
}

func configureDesktop(app *cli.App) {
	app.Flags = append(app.Flags,
		&cli.StringFlag{Name: desktopFlag, Usage: desktopFlagUsage, Value: desktopWails},
		&cli.BoolFlag{Name: gpuiEndpointFlag, Hidden: true},
		&cli.StringFlag{Name: hostFlag, Hidden: true},
	)
	app.Before = validateDesktop
}

func validateDesktop(c *cli.Context) error {
	if c.Bool(gpuiEndpointFlag) {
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
	if c.String(desktopFlag) != desktopGPUI {
		return launchDesktop(c, detachProcess)
	}
	bin, err := gpuiBinary()
	if err != nil {
		return err
	}
	if host := c.String(hostFlag); host != "" {
		return openRemoteGPUI(c.Context, bin, host)
	}
	return launchDesktop(c, func(spec launch.WorkbenchSpec, env []string) error {
		return detachWith(spec, env, func(_ string, window launch.WorkbenchSpec, env []string) error {
			d := workbench.Discover()
			if d.Socket != window.Socket || d.GRPC == "" {
				return errGPUIAbsent
			}
			if err := d.ValidateSockets(); err != nil {
				return err
			}
			return openGPUI(c.Context, bin, window, env)
		})
	})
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
	spec, log := launch.WorkbenchSpec{Host: host, Socket: socket, Scoped: userscope.Available()}, workbench.WindowLog(socket)
	if err := launch.DetachGPUI(ctx, bin, endpoint, spec, os.Environ(), log); err != nil {
		return interrupted(err)
	}
	_ = config.RememberHost(host)
	fmt.Fprintf(os.Stdout, openedRemoteFormat, gpuiSubject, host, log)
	return nil
}
