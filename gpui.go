//go:build !headless

package main

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"syscall"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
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
		&cli.BoolFlag{Name: attachFlag, Usage: attachFlagUsage},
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
	if c.Bool(attachFlag) && c.String(desktopFlag) != desktopGPUI {
		return errGPUIAttachOnly
	}
	switch c.String(desktopFlag) {
	case desktopWails:
		return nil
	case desktopGPUI:
		unsupported := c.NArg() != 0 || c.IsSet(ticketFlag) || c.IsSet(linearIssueFlag) || c.IsSet(workbenchSpecFlag)
		if c.Bool(attachFlag) && (unsupported || c.IsSet(runnerFlag)) {
			return errGPUIAttachOptions
		}
		if unsupported {
			return errGPUIUnsupported
		}
		return nil
	default:
		return errDesktop
	}
}

func openDesktop(c *cli.Context) error {
	if c.Bool(gpuiEndpointFlag) || c.Bool(attachFlag) {
		return attachGPUI(c.Bool(gpuiEndpointFlag))
	}
	if c.String(desktopFlag) != desktopGPUI {
		return launchDesktop(c, detachProcess)
	}
	cfg, err := config.Resolve()
	if err != nil {
		return fmt.Errorf("%w: %w", errGPUIUnsupported, err)
	}
	saved, err := session.Scan(cfg.Root)
	if err != nil {
		return err
	}
	if len(saved) == 0 {
		return errGPUIUnsupported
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
			return openGPUI(bin, window, env, false)
		})
	})
}

func attachGPUI(resolve bool) error {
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
		if resolve {
			_, err := fmt.Fprint(os.Stdout, d.GRPC)
			return err
		}
		if _, err := daemonWindows(d.GRPC); err != nil {
			return fmt.Errorf("%w: %w", errGPUIHandshake, err)
		}
		bin, err := gpuiBinary()
		if err != nil {
			return err
		}
		return openGPUI(bin, launch.WorkbenchSpec{Socket: d.Socket, Scoped: userscope.Available()}, os.Environ(), true)
	})
}

func openGPUI(bin string, spec launch.WorkbenchSpec, env []string, attach bool) error {
	log := workbench.WindowLog(spec.Socket)
	if err := launch.DetachGPUI(bin, spec, attach, env, log); err != nil {
		return err
	}
	fmt.Fprintf(os.Stdout, openedFormat, gpuiSubject, log, workbench.ProcessLog(spec.Socket))
	return nil
}
