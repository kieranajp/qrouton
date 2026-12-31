package main

import (
	"errors"

	"github.com/kieranajp/qrouton/internal/userscope"
)

var (
	errDesktop         = errors.New("unknown desktop, use --desktop gpui or --desktop wails")
	errGPUIUnsupported = errors.New("unexpected arguments for the GPUI desktop")
	errGPUIHost        = errors.New("--host needs --desktop gpui and accepts no other options")
	errGPUISession     = errors.New("--session and --notice need --desktop gpui")
	errGPUIResolve     = errors.New("--gpui-endpoint and --gpui-revive accept no other options")
	errGPUIAbsent      = errors.New("no workbench is running, start qrouton first")
	errGPUILegacy      = errors.New("this workbench has no published gRPC endpoint, use qrouton --desktop wails")
	errGPUIMissing     = errors.New("qrouton-gpui is not installed beside qrouton")
	errGPUIBinary      = errors.New("the qrouton-gpui beside qrouton must be an executable file that only you or root can change")
	errNoDisplay       = errors.New("there is no display to open a window on, because WAYLAND_DISPLAY and DISPLAY are both unset and no desktop answers on wayland-0; qrouton possess leaves a daemon running here without one")
)

var (
	errServiceUnsettled = errors.New("systemd has not finished starting or stopping the qrouton service; " + serviceLogHint)
	errServiceDown      = errors.New("the qrouton service is not running a daemon")
	errOvertaken        = errors.New("the qrouton service started a daemon first")
	errServiceGone      = errors.New("the qrouton service that runs this daemon is no longer set up, or its unit is not one that qrouton wrote")
	errServiceOverrides = errors.New("the service reads its settings from config.json, so save QROUTON_ROOT and QROUTON_ORGS there as root and orgs and unset them, then try again")
	errServiceLinger    = errors.New("linger is off, so it would stop when you log out; run " + userscope.EnableLingerCmd + ", or accept that with qrouton possess enable")
	errBuildUnfit       = errors.New("the program the qrouton service runs did not pass its startup check")
	errCheckSlow        = errors.New("its startup check did not finish in time")
	errNoCheck          = errors.New("it is from before the startup check")
	errRehearsed        = errors.New("the daemon would have published here")
	errDaemonService    = errors.New("only systemd runs this command, except with --check")
	errSocketsGone      = errors.New("the daemon's sockets were removed as it started")
	errTerminated       = errors.New("ended by a signal")
)

// These reach the user as the reason in a restart's answer.
var (
	errRestartManaged   = errors.New("systemd runs this daemon, which cannot restart with work running yet; finish the work, then run qrouton possess")
	errRestartedAlready = errors.New("another daemon has already taken over")
	errSameBuild        = errors.New("the daemon already runs the installed build")
	errUnopened         = errors.New("macOS has not let it run yet; open it once, then try again")
	errRestartBusy      = errors.New("work is still running; finish or unload it, or use --force to stop the agents and reopen their sessions")
	errRestartRootMoves = errors.New("the sessions folder has changed in the settings, and the new daemon would not find the running sessions there; finish or unload them first")
	errRestartUnread    = errors.New("the list of sessions to reopen did not reach the new daemon")
	errCannotReopen     = errors.New("it is too old to reopen your sessions; finish or unload them first")
	errUnfinished       = errors.New("the qrouton-gpui beside it is of another build; finish the install, then try again")
	errRestartStarting  = errors.New("a session is still being started or opened; try again in a moment")
	errTooOldToRestart  = errors.New("the running daemon is too old to restart with its sessions, so nothing was stopped; finish or unload its work, then run qrouton possess")
	errOldDaemonStays   = errors.New("the old daemon has not stopped, so its agent may still be running")
)

// exitError is a reason systemd reads from the exit code.
type exitError struct {
	code int
	error
}

func (e *exitError) Unwrap() error { return e.error }

// incompatibleError is a daemon that speaks another protocol than this build.
type incompatibleError struct{ error }

func (e *incompatibleError) Unwrap() error { return e.error }

type storageError struct {
	message string
	cause   error
}

func (e *storageError) Error() string { return e.message }
func (e *storageError) Unwrap() error { return e.cause }
