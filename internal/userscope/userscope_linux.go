package userscope

import (
	"context"
	"os"
	"os/exec"
	"strconv"
	"strings"
	"time"

	"github.com/kieranajp/qrouton/internal/randomid"
)

const (
	Supported = true

	probeTimeout = 5 * time.Second
	suffixBytes  = 4
	maxSlugBytes = 64
)

// run is the probe's command seam.
var run = func(ctx context.Context, argv []string) error {
	return exec.CommandContext(ctx, argv[0], argv[1:]...).Run()
}

// Available reports whether a user manager starts a scope with the wrap's flags.
// systemd before 254 rejects --expand-environment=no, so it falls back here
// rather than failing every child.
func Available() bool {
	ctx, cancel := context.WithTimeout(context.Background(), probeTimeout)
	defer cancel()
	return run(ctx, append(prefix(), endOfFlags, probeCommand)) == nil
}

// Lingers reports whether this user's manager outlives their last logout. One
// that does not takes the scopes it holds with it.
func Lingers() bool {
	ctx, cancel := context.WithTimeout(context.Background(), probeTimeout)
	defer cancel()
	out, err := exec.CommandContext(ctx, loginctl, showUser, strconv.Itoa(os.Getuid()), lingerProperty, valueFlag).Output()
	return err == nil && strings.TrimSpace(string(out)) == lingerOn
}

// Wrap prefixes argv so systemd-run creates the scope around itself and then
// execs argv in place, keeping its pid. --collect unloads a failed scope too.
func Wrap(argv []string, unit string, properties ...string) []string {
	// systemd-run uses the full command line as the journaled description by default.
	out := append(prefix(), unitFlagPrefix+unit, descriptionPrefix+unit)
	for _, p := range properties {
		out = append(out, propertyFlag, p)
	}
	out = append(out, endOfFlags)
	return append(out, argv...)
}

func prefix() []string {
	return []string{systemdRun, userFlag, scopeFlag, quietFlag, noExpandFlag, collectFlag}
}

func SessionUnit(slug string) string { return unit(sessionUnitPrefix + unitSafe(slug) + "-") }

func TabUnit() string { return unit(tabUnitPrefix) }

func WorkbenchUnit() string { return unit(workbenchUnitPrefix) }

func unit(prefix string) string { return prefix + randomid.Hex(suffixBytes) + unitSuffix }

func unitSafe(slug string) string {
	if len(slug) > maxSlugBytes {
		slug = slug[:maxSlugBytes]
	}
	return strings.Map(func(r rune) rune {
		switch {
		case r >= 'a' && r <= 'z', r >= 'A' && r <= 'Z', r >= '0' && r <= '9', r == '-', r == '_', r == '.':
			return r
		}
		return '_'
	}, slug)
}
