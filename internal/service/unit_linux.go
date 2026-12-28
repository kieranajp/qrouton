package service

import (
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"unicode"
)

// unit is what varies between one qrouton.service and another.
type unit struct {
	binary, configHome, cacheHome string
}

func (u unit) render() (string, error) {
	for _, path := range []string{u.binary, u.configHome, u.cacheHome} {
		if path != "" && !filepath.IsAbs(path) || strings.ContainsFunc(path, unwritable) {
			return "", fmt.Errorf("%w: %q", ErrPath, path)
		}
	}
	if u.binary == "" {
		return "", ErrPath
	}
	// The user manager can hold values that this terminal does not, and any of
	// them would send the daemon to other settings.
	var environment strings.Builder
	unset := overrideEnvVars
	for _, set := range []struct{ name, value string }{{configHomeEnvVar, u.configHome}, {cacheHomeEnvVar, u.cacheHome}} {
		if set.value == "" {
			unset += " " + set.name
			continue
		}
		fmt.Fprintf(&environment, "%s\"%s=%s\"\n", environmentPrefix, set.name, escapeSpecifiers(set.value))
	}
	environment.WriteString(unsetPrefix + unset + "\n")
	// systemd neither unquotes the condition's path nor halves a $ in a
	// program's, so $ is kept by turning expansion off.
	program := escapeSpecifiers(u.binary)
	exec := program
	if strings.Contains(exec, "$") {
		exec = noExpansion + exec
	}
	if strings.ContainsFunc(exec, unicode.IsSpace) {
		exec = `"` + exec + `"`
	}
	return fmt.Sprintf(unitTemplate, program, environment.String(), exec), nil
}

func unwritable(r rune) bool { return unicode.IsControl(r) || strings.ContainsRune(`"'\`, r) }

func escapeSpecifiers(s string) string { return strings.ReplaceAll(s, "%", "%%") }

func unescapeSpecifiers(s string) string { return strings.ReplaceAll(s, "%%", "%") }

// runsDaemon reports whether the unit that systemd holds, as show describes it,
// runs what render writes. The unit's file may say something else by now.
func runsDaemon(shown map[string]string) bool {
	program, rest, _ := strings.Cut(strings.TrimPrefix(shown["ExecStart"], shownPathPrefix), shownArguments)
	unset := strings.Fields(shown["UnsetEnvironment"])
	return program != "" && strings.HasPrefix(rest, program+daemonArguments+shownFieldEnd) &&
		!slices.ContainsFunc(strings.Fields(overrideEnvVars), func(name string) bool { return !slices.Contains(unset, name) })
}

// runsWritten reports whether systemd holds a program that the unit or one of its
// drop-ins sets. Someone may have edited the one that qrouton wrote.
func runsWritten(shown map[string]string, body string) bool {
	_, rest, _ := strings.Cut(shown["ExecStart"], shownArguments)
	for _, path := range strings.Fields(shown["DropInPaths"]) {
		dropIn, _ := os.ReadFile(path)
		body += "\n" + string(dropIn)
	}
	for line := range strings.Lines(body) {
		exec, ok := strings.CutPrefix(strings.TrimSpace(line), execPrefix)
		exec = unescapeSpecifiers(strings.TrimLeft(strings.ReplaceAll(exec, `"`, ""), execPrefixes))
		if ok && exec != "" && strings.HasPrefix(rest, exec+shownFieldEnd) {
			return true
		}
	}
	return false
}

// parseUnit reads back a unit that render wrote, and refuses any other.
func parseUnit(body string) (unit, bool) {
	if first, _, _ := strings.Cut(body, "\n"); first != unitMark {
		return unit{}, false
	}
	var u unit
	for line := range strings.Lines(body) {
		line = strings.TrimSuffix(line, "\n")
		if exec, ok := strings.CutPrefix(line, execPrefix); ok {
			exec = strings.TrimSuffix(exec, daemonArguments)
			u.binary = unescapeSpecifiers(strings.TrimPrefix(strings.Trim(exec, `"`), noExpansion))
		}
		if set, ok := strings.CutPrefix(line, environmentPrefix); ok {
			name, value, _ := strings.Cut(strings.Trim(set, `"`), "=")
			switch name {
			case configHomeEnvVar:
				u.configHome = unescapeSpecifiers(value)
			case cacheHomeEnvVar:
				u.cacheHome = unescapeSpecifiers(value)
			}
		}
	}
	return u, true
}
