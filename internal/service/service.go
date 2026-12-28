// Package service has systemd's user manager run the qrouton daemon. Only Linux
// has one; elsewhere nothing is supported and every query finds nothing.
package service

import (
	"errors"
	"fmt"
	"path/filepath"
)

var (
	ErrUnsupported = errors.New("only Linux with systemd can run the qrouton service")
	ErrNoManager   = errors.New("no systemd user manager answers here")
	ErrSlow        = errors.New("systemd did not answer in time")
	ErrMasked      = errors.New("the qrouton service is masked; run systemctl --user unmask qrouton.service first")
	ErrForeign     = errors.New("qrouton.service was not written by qrouton, so it is left alone; move it aside first")
	ErrOccupied    = errors.New("systemd is still running a qrouton.service that qrouton did not write, or cannot tell that it wrote, so it is left alone; stop it first")
	ErrLinked      = errors.New("~/.config/systemd/user/qrouton.service is a symbolic link, so it is left alone; move it aside first")
	ErrPath        = errors.New("systemd cannot run a program or use a folder whose path is relative or holds a quote, a backslash or a control character")
	ErrEnvironment = errors.New("systemd's environment could not be read")
	ErrNotLoaded   = errors.New("systemd did not load the qrouton service that was written")
)

// Owner is who wrote a unit. One that nothing shows to be qrouton's is foreign.
type Owner int

const (
	OwnerNone Owner = iota
	OwnerQrouton
	OwnerForeign
)

const (
	// ExitServing is a daemon that found another one serving.
	ExitServing = 69
	// ExitConfig is a daemon whose config.json cannot be used.
	ExitConfig = 78
	// ExitTerminated is a daemon ended by SIGTERM or SIGINT.
	ExitTerminated = 143
)

// State is what systemd says of the service. The zero State is a machine with
// no user manager.
type State struct {
	Manager bool
	// Owner is who wrote the unit's file as it is now.
	Owner Owner
	// Loaded is who wrote the unit that systemd holds and acts on, which can
	// differ from the file until systemd next reloads.
	Loaded Owner
	// Linked is a unit file that is a symbolic link, which somebody arranged. It
	// says nothing of who wrote what the link leads to.
	Linked  bool
	Enabled bool
	Masked  bool

	// Active and Sub are systemd's own words for the run state.
	Active, Sub string
	// Job is a start, stop or restart that systemd has yet to finish.
	Job bool

	// Binary, ConfigHome and CacheHome are what the unit runs the daemon with.
	Binary, ConfigHome, CacheHome string

	// Result, ExitCode and Signal describe how the last run ended.
	Result           string
	ExitCode, Signal int
	// Skipped is a start that systemd passed over because the binary has gone.
	Skipped bool
}

// Ours reports whether the service is qrouton's to use: its own file, not linked
// or masked, and loaded by systemd.
func (s State) Ours() bool {
	return s.Manager && !s.Masked && !s.Linked && s.Owner == OwnerQrouton && s.Loaded == OwnerQrouton
}

// Restarting is a service waiting out the pause before systemd starts it again.
func (s State) Restarting() bool {
	return s.Active == activeActivating && (s.Sub == subAutoRestart || s.Sub == subAutoRestartQueued)
}

// Moving reports whether the service is on its way up or down.
func (s State) Moving() bool {
	return s.Job || s.Active == activeActivating || s.Active == activeDeactivating || s.Active == activeReloading
}

// Running reports whether systemd believes the daemon is up, which it can for a
// moment after the daemon has died.
func (s State) Running() bool { return s.Active == activeActive }

// Up reports whether the service is running or on its way up or down.
func (s State) Up() bool { return s.Running() || s.Moving() }

// Failed reports whether the last daemon ended badly. One that gave way to
// another daemon did not.
func (s State) Failed() bool { return s.Active == activeFailed && s.ExitCode != ExitServing }

// Cancelled is a service told to stop while it waited to restart. The daemon had
// already gone, so only its last result says that it did not end well.
func (s State) Cancelled() bool {
	return s.Active == activeInactive && s.Result != "" && s.Result != resultSuccess
}

// Reason says why the service is not running a daemon, or is empty.
func (s State) Reason() string {
	switch {
	case s.Masked:
		return reasonMasked
	case s.Skipped:
		return fmt.Sprintf(reasonSkippedFormat, s.Binary)
	case s.ExitCode == ExitServing:
		return reasonServing
	case s.ExitCode == ExitConfig:
		return reasonConfig
	case s.Result == resultStartLimit:
		return reasonStartLimit
	case s.Result == resultTimeout:
		return reasonTimeout
	case s.Signal != 0:
		return fmt.Sprintf(reasonSignalFormat, s.Signal)
	case s.ExitCode != 0 && s.ExitCode != ExitTerminated:
		return fmt.Sprintf(reasonExitFormat, s.ExitCode)
	case s.Result != "" && s.Result != resultSuccess:
		return fmt.Sprintf(reasonResultFormat, s.Result)
	}
	return ""
}

// Runs reports whether the service would start bin over the same config and
// cache folders. Each folder is empty where the environment names none.
func (s State) Runs(bin, configHome, cacheHome, home string) bool {
	at := func(dir, fallback string) string {
		if dir == "" {
			return filepath.Join(home, fallback)
		}
		return filepath.Clean(dir)
	}
	return s.Binary == bin && at(s.ConfigHome, configHomeFallback) == at(configHome, configHomeFallback) &&
		at(s.CacheHome, cacheHomeFallback) == at(cacheHome, cacheHomeFallback)
}
