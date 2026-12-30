//go:build !headless

package main

import (
	"cmp"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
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

func configureDesktop(app *cli.App) {
	app.Flags = append(app.Flags,
		&cli.StringFlag{Name: desktopFlag, Usage: desktopFlagUsage, DefaultText: strconv.Quote(defaultDesktop)},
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
	named := c.IsSet(desktopFlag)
	if cmp.Or(c.String(desktopFlag), defaultDesktop) != desktopGPUI {
		return launchDesktop(c, detachProcess)
	}
	bin, unusable := gpuiBinary()
	if unusable != nil && named {
		return unusable
	}
	return launchDesktop(c, func(spec launch.WorkbenchSpec, env []string) error {
		return detachWith(spec, env, func(launcher string, window launch.WorkbenchSpec, env []string) error {
			err := unusable
			if err == nil {
				err = openLocalGPUI(bin, window, env)
			}
			if err == nil || named {
				return err
			}
			return fallBack(launcher, window, env, err)
		})
	})
}

func openLocalGPUI(bin string, window launch.WorkbenchSpec, env []string) error {
	d := workbench.Discover()
	if d.Socket != window.Socket || d.GRPC == "" {
		return errGPUIAbsent
	}
	if err := d.ValidateSockets(); err != nil {
		return err
	}
	return openGPUI(bin, window, env)
}

// fallBack opens Wails if it could work where GPUI did not. Both would meet the
// same daemon, so its refusal is returned as it is.
func fallBack(launcher string, spec launch.WorkbenchSpec, env []string, reason error) error {
	if !slices.ContainsFunc([]error{errGPUIMissing, errGPUIBinary, launch.ErrCannotDraw, launch.ErrWorkbenchExited, launch.ErrWorkbenchNotReady},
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

func openGPUI(bin string, spec launch.WorkbenchSpec, env []string) error {
	log := workbench.WindowLog(spec.Socket)
	if err := launch.DetachGPUI(bin, spec, env, log); err != nil {
		return err
	}
	fmt.Fprintf(os.Stdout, openedFormat, gpuiSubject, log, daemonLog(spec.Socket))
	return nil
}
