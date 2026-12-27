package service

import (
	"fmt"
	"path/filepath"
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
	var environment strings.Builder
	for _, set := range []struct{ name, value string }{{configHomeEnvVar, u.configHome}, {cacheHomeEnvVar, u.cacheHome}} {
		if set.value != "" {
			fmt.Fprintf(&environment, "%s\"%s=%s\"\n", environmentPrefix, set.name, escapeSpecifiers(set.value))
		}
	}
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

// parseUnit reads back a unit that render wrote, and refuses any other.
func parseUnit(body string) (unit, bool) {
	if first, _, _ := strings.Cut(body, "\n"); first != unitMark {
		return unit{}, false
	}
	var u unit
	for line := range strings.Lines(body) {
		line = strings.TrimSuffix(line, "\n")
		if exec, ok := strings.CutPrefix(line, execPrefix); ok {
			exec = strings.TrimSuffix(exec, " internal "+DaemonSubcommand)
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
