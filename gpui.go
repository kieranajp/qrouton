//go:build !headless && !windows

package main

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"syscall"

	"github.com/kieranajp/qrouton/internal/launch"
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
	return launchDesktop(c, func(spec launch.WorkbenchSpec, env []string) error {
		return detachWith(spec, env, func(_ string, window launch.WorkbenchSpec, env []string) error {
			d := workbench.Discover()
			if d.Socket != window.Socket || d.GRPC == "" {
				return errGPUIAbsent
			}
			if err := d.ValidateSockets(); err != nil {
				return err
			}
			return openGPUI(bin, window, env)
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

func openGPUI(bin string, spec launch.WorkbenchSpec, env []string) error {
	log := workbench.WindowLog(spec.Socket)
	if err := launch.DetachGPUI(bin, spec, env, log); err != nil {
		return err
	}
	fmt.Fprintf(os.Stdout, openedFormat, gpuiSubject, log, workbench.ProcessLog(spec.Socket))
	return nil
}
