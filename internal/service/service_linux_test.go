package service

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

// systemd is a scripted systemctl that records its arguments and answers show
// from a file.
type systemd struct{ calls, shown, unit string }

func newSystemd(t *testing.T) *systemd {
	t.Helper()
	dir, home := t.TempDir(), t.TempDir()
	s := &systemd{calls: filepath.Join(dir, "calls"), shown: filepath.Join(dir, "shown"), unit: filepath.Join(home, unitDir, unitName)}
	t.Setenv("HOME", home)
	t.Setenv("XDG_CONFIG_HOME", "")
	t.Setenv("XDG_CACHE_HOME", "")
	script := `#!/bin/sh
echo "$*" >> ` + s.calls + `
case "$2" in
show) cat ` + s.shown + ` ;;
enable) echo UnitFileState=enabled >> ` + s.shown + `; echo FragmentPath=` + s.unit + ` >> ` + s.shown + `
	echo 'ExecStart={ path=/usr/bin/qrouton ; argv[]=/usr/bin/qrouton internal daemon ; ignore_errors=no }' >> ` + s.shown + `
	echo UnsetEnvironment=QROUTON_ROOT QROUTON_ORGS >> ` + s.shown + ` ;;
esac
`
	fake := filepath.Join(dir, "systemctl")
	if err := os.WriteFile(fake, []byte(script), 0o755); err != nil {
		t.Fatal(err)
	}
	t.Setenv(FakeSystemctlEnvVar, fake)
	s.show(t, "LoadState=not-found", "ActiveState=inactive", "SubState=dead")
	return s
}

func (s *systemd) show(t *testing.T, lines ...string) {
	t.Helper()
	if err := os.WriteFile(s.shown, []byte(strings.Join(lines, "\n")+"\n"), 0o644); err != nil {
		t.Fatal(err)
	}
}

func (s *systemd) write(t *testing.T, body string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(s.unit), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(s.unit, []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
}

func (s *systemd) link(t *testing.T, target string) {
	t.Helper()
	if err := errors.Join(os.MkdirAll(filepath.Dir(s.unit), 0o755), os.Symlink(target, s.unit)); err != nil {
		t.Fatal(err)
	}
}

func elsewhere(t *testing.T, body string) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), unitName)
	if err := os.WriteFile(path, []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
	return path
}

func (s *systemd) verbs(t *testing.T) (verbs []string) {
	t.Helper()
	body, err := os.ReadFile(s.calls)
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		t.Fatal(err)
	}
	for line := range strings.Lines(string(body)) {
		if verb := strings.Fields(line)[1]; verb != "show" {
			verbs = append(verbs, verb)
		}
	}
	return verbs
}

// Catches a drift from the agreed unit, whose exit codes and limits the daemon
// relies on.
func TestTheUnitIsExact(t *testing.T) {
	got, err := unit{binary: "/usr/bin/qrouton"}.render()
	const want = `# Written by qrouton.
[Unit]
ConditionFileIsExecutable=/usr/bin/qrouton
StartLimitIntervalSec=300
StartLimitBurst=5

[Service]
Type=notify
UnsetEnvironment=QROUTON_ROOT QROUTON_ORGS XDG_CONFIG_HOME XDG_CACHE_HOME
ExecStart=/usr/bin/qrouton internal daemon
TimeoutStartSec=20
Restart=on-failure
RestartSec=1
SuccessExitStatus=143
RestartForceExitStatus=143
RestartPreventExitStatus=69 78
KillMode=mixed
TimeoutStopSec=20
ManagedOOMPreference=avoid

[Install]
WantedBy=default.target
`
	if err != nil || got != want {
		t.Fatalf("rendered %v\n%s", err, got)
	}
}

// Catches a path that systemd would split, expand or refuse, and one that reads
// back as another program than was written.
func TestPathsSurviveTheUnit(t *testing.T) {
	for _, tc := range []struct {
		unit
		condition, exec, environment string
	}{
		{unit{binary: "/opt/my tools/qrouton"}, "/opt/my tools/qrouton", `"/opt/my tools/qrouton" internal`, ""},
		{unit{binary: "/opt/100%/qrouton"}, "/opt/100%%/qrouton", "/opt/100%%/qrouton internal", ""},
		{unit{binary: "/opt/a$HOME/qrouton"}, "/opt/a$HOME/qrouton", ":/opt/a$HOME/qrouton internal", ""},
		{unit{binary: "/opt/a $b%/qrouton"}, "/opt/a $b%%/qrouton", `":/opt/a $b%%/qrouton" internal`, ""},
		{unit{binary: "/q", configHome: "/a b%$c", cacheHome: "/cache"}, "/q", "/q internal", "Environment=\"XDG_CONFIG_HOME=/a b%%$c\"\nEnvironment=\"XDG_CACHE_HOME=/cache\"\nUnsetEnvironment=QROUTON_ROOT QROUTON_ORGS\n"},
		{unit{binary: "/q", cacheHome: "/cache"}, "/q", "/q internal", "XDG_CACHE_HOME=/cache\"\nUnsetEnvironment=QROUTON_ROOT QROUTON_ORGS XDG_CONFIG_HOME\n"},
	} {
		body, err := tc.render()
		if err != nil {
			t.Fatal(err)
		}
		for _, line := range []string{"ConditionFileIsExecutable=" + tc.condition + "\n", "\nExecStart=" + tc.exec, tc.environment} {
			if !strings.Contains(body, line) {
				t.Errorf("%+v rendered without %q:\n%s", tc.unit, line, body)
			}
		}
		if read, ok := parseUnit(body); !ok || read != tc.unit {
			t.Errorf("%+v read back as %+v, %v", tc.unit, read, ok)
		}
	}
	for _, path := range []string{"", "qrouton", "/a\"b", "/a'b", `/a\b`, "/a\nExecStart=/bin/sh"} {
		if body, err := (unit{binary: path}).render(); !errors.Is(err, ErrPath) {
			t.Errorf("%q rendered %v\n%s", path, err, body)
		}
	}
	if _, err := (unit{binary: "/q", configHome: "relative"}).render(); !errors.Is(err, ErrPath) {
		t.Errorf("a relative config folder rendered %v", err)
	}
}

// Catches a run state read as another, which would start a rival daemon or wait
// for one that is not coming.
func TestStatesAreRead(t *testing.T) {
	ours, _ := unit{binary: "/usr/bin/qrouton", configHome: "/c"}.render()
	const (
		runsOurs   = "ExecStart={ path=/opt/a b/qrouton ; argv[]=/opt/a b/qrouton internal daemon ; ignore_errors=no ; start_time=[n/a] ; pid=0 }"
		unsetsOurs = "UnsetEnvironment=QROUTON_ROOT QROUTON_ORGS XDG_CACHE_HOME"
	)
	for name, tc := range map[string]struct {
		unit  string
		lines []string
		check func(State) bool
	}{
		"never enabled": {"", []string{"LoadState=not-found", "ActiveState=inactive", "FragmentPath="},
			func(s State) bool {
				return s.Manager && s.Owner == OwnerNone && !s.Moving() && !s.Running() && !s.Failed()
			}},
		"serving": {ours, []string{"LoadState=loaded", "ActiveState=active", "SubState=running", "UnitFileState=enabled", "FragmentPath=UNIT", "ExecMainCode=0", "ExecMainStatus=0"},
			func(s State) bool {
				return s.Ours() && s.Enabled && s.Running() && !s.Moving() && s.Binary == "/usr/bin/qrouton" && s.ConfigHome == "/c"
			}},
		"starting": {ours, []string{"LoadState=loaded", "ActiveState=activating", "SubState=start", "FragmentPath=UNIT", "Job=12"},
			func(s State) bool { return s.Moving() && !s.Restarting() && !s.Enabled }},
		"restart queued behind a live daemon": {ours, []string{"LoadState=loaded", "ActiveState=active", "FragmentPath=UNIT", "Job=12"},
			func(s State) bool { return s.Moving() && s.Running() }},
		"waiting to restart": {ours, []string{"LoadState=loaded", "ActiveState=activating", "SubState=auto-restart", "FragmentPath=UNIT", "Result=signal", "ExecMainCode=2", "ExecMainStatus=9"},
			func(s State) bool { return s.Moving() && s.Restarting() && strings.Contains(s.Reason(), "signal 9") }},
		"bad config": {ours, []string{"LoadState=loaded", "ActiveState=failed", "SubState=failed", "FragmentPath=UNIT", "Result=exit-code", "ExecMainCode=1", "ExecMainStatus=78"},
			func(s State) bool { return s.Failed() && s.Reason() == reasonConfig }},
		"gave way": {ours, []string{"LoadState=loaded", "ActiveState=failed", "FragmentPath=UNIT", "Result=exit-code", "ExecMainCode=1", "ExecMainStatus=69"},
			func(s State) bool { return !s.Failed() && s.Reason() == reasonServing }},
		"too many starts": {ours, []string{"LoadState=loaded", "ActiveState=failed", "FragmentPath=UNIT", "Result=start-limit-hit", "ExecMainCode=0"},
			func(s State) bool { return s.Failed() && s.Reason() == reasonStartLimit }},
		"stopped": {ours, []string{"LoadState=loaded", "ActiveState=inactive", "FragmentPath=UNIT", "Result=success", "ExecMainCode=1", "ExecMainStatus=143", "ConditionResult=yes", "ConditionTimestampMonotonic=5"},
			func(s State) bool { return !s.Failed() && !s.Moving() && s.Reason() == "" }},
		"binary gone": {ours, []string{"LoadState=loaded", "ActiveState=inactive", "FragmentPath=UNIT", "ConditionResult=no", "ConditionTimestampMonotonic=5"},
			func(s State) bool { return s.Skipped && strings.Contains(s.Reason(), "/usr/bin/qrouton") }},
		"never tried": {ours, []string{"LoadState=loaded", "ActiveState=inactive", "FragmentPath=UNIT", "ConditionResult=no", "ConditionTimestampMonotonic=0"},
			func(s State) bool { return !s.Skipped && s.Reason() == "" }},
		"masked": {"", []string{"LoadState=masked", "ActiveState=inactive", "UnitFileState=masked", "FragmentPath=UNIT"},
			func(s State) bool { return s.Masked && !s.Ours() && s.Reason() == reasonMasked }},
		"someone else's": {"[Service]\nExecStart=/usr/bin/qrouton internal daemon\n", []string{"LoadState=loaded", "ActiveState=active", "UnitFileState=enabled", "FragmentPath=UNIT"},
			func(s State) bool { return s.Owner == OwnerForeign && !s.Ours() && s.Binary == "" }},
		"qrouton's, but in another folder": {ours, []string{"LoadState=loaded", "ActiveState=active", "FragmentPath=ELSEWHERE"},
			func(s State) bool { return s.Owner == OwnerForeign && s.Binary == "" }},
		"deleted while running": {"", []string{"LoadState=loaded", "ActiveState=active", "FragmentPath=UNIT", "NeedDaemonReload=yes", runsOurs, unsetsOurs},
			func(s State) bool { return s.Ours() && s.Binary == "" }},
		"someone else's, deleted while running": {"", []string{"LoadState=loaded", "ActiveState=active", "FragmentPath=UNIT", "NeedDaemonReload=yes", runsOurs},
			func(s State) bool { return !s.Ours() && s.Owner == OwnerNone && s.Loaded == OwnerForeign }},
		"qrouton's, with someone else's loaded": {ours, []string{"LoadState=loaded", "ActiveState=active", "FragmentPath=UNIT", "NeedDaemonReload=yes", "ExecStart={ path=/bin/true ; argv[]=/bin/true ; ignore_errors=no }"},
			func(s State) bool { return !s.Ours() && s.Owner == OwnerQrouton && s.Loaded == OwnerForeign }},
		"qrouton's, with someone else's loaded and a file too old to notice": {ours, []string{"LoadState=loaded", "ActiveState=active", "FragmentPath=UNIT", "NeedDaemonReload=no", "ExecStart={ path=/bin/true ; argv[]=/bin/true ; ignore_errors=no }"},
			func(s State) bool { return !s.Ours() && s.Loaded == OwnerForeign }},
		"qrouton's, with a drop-in that wraps the program": {ours, []string{"LoadState=loaded", "ActiveState=active", "FragmentPath=UNIT", "NeedDaemonReload=no", "DropInPaths=DROPIN", "ExecStart={ path=/bin/nice ; argv[]=/bin/nice /usr/bin/qrouton internal daemon ; ignore_errors=no }"},
			func(s State) bool { return s.Ours() }},
		"qrouton's, with someone else's loaded and a drop-in": {ours, []string{"LoadState=loaded", "ActiveState=active", "FragmentPath=UNIT", "NeedDaemonReload=no", "DropInPaths=DROPIN", "ExecStart={ path=/bin/true ; argv[]=/bin/true ; ignore_errors=no }"},
			func(s State) bool { return !s.Ours() && s.Loaded == OwnerForeign }},
		"qrouton's, with someone else's drop-in until a reload": {ours, []string{"LoadState=loaded", "ActiveState=active", "FragmentPath=UNIT", "NeedDaemonReload=yes", "DropInPaths=DROPIN", "ExecStart={ path=/bin/nice ; argv[]=/bin/nice /usr/bin/qrouton internal daemon ; ignore_errors=no }"},
			func(s State) bool { return !s.Ours() && s.Loaded == OwnerForeign }},
		"qrouton's, with its program edited": {strings.ReplaceAll(ours, "ExecStart=", "ExecStart=-/bin/env "), []string{"LoadState=loaded", "ActiveState=active", "FragmentPath=UNIT", "NeedDaemonReload=no", "ExecStart={ path=/bin/env ; argv[]=/bin/env /usr/bin/qrouton internal daemon ; ignore_errors=yes }"},
			func(s State) bool { return s.Ours() }},
		"qrouton's, changed since it was loaded": {ours, []string{"LoadState=loaded", "ActiveState=active", "FragmentPath=UNIT", "NeedDaemonReload=yes", runsOurs, unsetsOurs},
			func(s State) bool { return s.Ours() && s.Loaded == OwnerQrouton }},
	} {
		t.Run(name, func(t *testing.T) {
			fake := newSystemd(t)
			if tc.unit != "" {
				fake.write(t, tc.unit)
			}
			elsewhere := filepath.Join(t.TempDir(), unitName)
			if err := os.WriteFile(elsewhere, []byte(tc.unit), 0o644); err != nil {
				t.Fatal(err)
			}
			dropIn := filepath.Join(t.TempDir(), "wrap.conf")
			if err := os.WriteFile(dropIn, []byte("[Service]\nExecStart=\nExecStart=/bin/nice /usr/bin/qrouton internal daemon\n"), 0o644); err != nil {
				t.Fatal(err)
			}
			for i, line := range tc.lines {
				line = strings.ReplaceAll(line, "DROPIN", dropIn)
				line = strings.ReplaceAll(line, "ELSEWHERE", elsewhere)
				tc.lines[i] = strings.ReplaceAll(line, "UNIT", fake.unit)
			}
			if tc.unit == ours && !strings.Contains(strings.Join(tc.lines, "\n"), "ExecStart=") {
				tc.lines = append(tc.lines, runsOurs, unsetsOurs)
			}
			fake.show(t, tc.lines...)
			s, err := Query(t.Context())
			if err != nil || !tc.check(s) {
				t.Fatalf("read as %+v, %v, reason %q", s, err, s.Reason())
			}
		})
	}
}

// Catches enabling that overwrites or enables a unit somebody else wrote,
// masked or linked, and disabling that touches one.
func TestAUnitQroutonDidNotWriteIsLeftAlone(t *testing.T) {
	const theirs = "[Service]\nExecStart=/bin/true\n"
	for name, tc := range map[string]struct {
		lay  func(t *testing.T, s *systemd)
		want error
	}{
		"loaded": {want: ErrForeign, lay: func(t *testing.T, s *systemd) {
			s.write(t, theirs)
			s.show(t, "LoadState=loaded", "FragmentPath="+s.unit)
		}},
		"not yet read by systemd": {want: ErrForeign, lay: func(t *testing.T, s *systemd) { s.write(t, theirs) }},
		"a link that leads nowhere": {want: ErrLinked, lay: func(t *testing.T, s *systemd) {
			s.link(t, filepath.Join(t.TempDir(), "unmounted", unitName))
		}},
		"a link to their unit": {want: ErrLinked, lay: func(t *testing.T, s *systemd) {
			s.link(t, elsewhere(t, theirs))
			s.show(t, "LoadState=loaded", "FragmentPath="+s.unit)
		}},
		"a link to a unit qrouton wrote": {want: ErrLinked, lay: func(t *testing.T, s *systemd) {
			body, err := unit{binary: "/usr/bin/qrouton"}.render()
			if err != nil {
				t.Fatal(err)
			}
			target := elsewhere(t, body)
			s.link(t, target)
			s.show(t, "LoadState=loaded", "UnitFileState=linked", "FragmentPath="+target)
		}},
		"masked": {want: ErrMasked, lay: func(t *testing.T, s *systemd) {
			s.show(t, "LoadState=masked", "UnitFileState=masked", "FragmentPath="+s.unit)
		}},
		"masked but not yet read": {want: ErrMasked, lay: func(t *testing.T, s *systemd) {
			s.link(t, os.DevNull)
		}},
	} {
		t.Run(name, func(t *testing.T) {
			fake := newSystemd(t)
			tc.lay(t, fake)
			before, _ := os.ReadFile(fake.unit)
			link, _ := os.Readlink(fake.unit)
			if err := Enable(t.Context(), "/usr/bin/qrouton"); !errors.Is(err, tc.want) {
				t.Fatalf("enabling = %v, want %v", err, tc.want)
			}
			if err := Disable(t.Context()); err != nil && !errors.Is(err, tc.want) {
				t.Fatalf("disabling = %v", err)
			}
			if after, _ := os.ReadFile(fake.unit); string(after) != string(before) {
				t.Fatalf("the unit became\n%s", after)
			}
			if after, _ := os.Readlink(fake.unit); after != link {
				t.Fatalf("the link to %q now leads to %q", link, after)
			}
			if s, err := Query(t.Context()); err != nil || s.Ours() || s.Linked != errors.Is(tc.want, ErrLinked) || s.Masked != errors.Is(tc.want, ErrMasked) {
				t.Fatalf("the unit is read as %+v, %v", s, err)
			}
			if verbs := fake.verbs(t); len(verbs) != 0 {
				t.Fatalf("systemd was told to %v", verbs)
			}
		})
	}
}

// Catches enabling that takes over somebody else's running service once its file
// has gone, or that refuses for good over one that has ended.
func TestEnablingWaitsForAServiceWhoseUnitHasGone(t *testing.T) {
	const program = "\nExecStart={ path=/bin/true ; argv[]=/bin/true ; ignore_errors=no }"
	for active, want := range map[string]error{
		"ActiveState=active\nFragmentPath=UNIT" + program:   ErrOccupied,
		"ActiveState=inactive\nFragmentPath=UNIT" + program: nil,
		"LoadState=not-found\nActiveState=active":           ErrOccupied,
	} {
		fake := newSystemd(t)
		fake.show(t, strings.ReplaceAll(active, "UNIT", fake.unit))
		if err := Disable(t.Context()); err != nil || len(fake.verbs(t)) != 0 {
			t.Errorf("disabling a unit that is %s = %v", active, err)
		}
		if err := Enable(t.Context(), "/usr/bin/qrouton"); !errors.Is(err, want) {
			t.Errorf("enabling over a unit that is %s = %v, want %v", active, err, want)
		}
		if _, err := os.Stat(fake.unit); (err == nil) != (want == nil) {
			t.Errorf("enabling over a unit that is %s wrote it: %v", active, err == nil)
		}
	}
}

// Catches a queued stop, or one asked of a service that is up, reaching a unit
// that qrouton did not write.
func TestStopsReachOnlyQroutonsUnit(t *testing.T) {
	for name, stop := range map[string]func(context.Context) error{"stop": Stop, "queued stop": QueueStop} {
		fake := newSystemd(t)
		fake.link(t, elsewhere(t, "[Service]\nExecStart=/bin/true\n"))
		fake.show(t, "LoadState=loaded", "ActiveState=active", "FragmentPath="+fake.unit)
		if err := stop(t.Context()); !errors.Is(err, ErrForeign) || len(fake.verbs(t)) != 0 {
			t.Errorf("a %s = %v, and systemd was told to %v", name, err, fake.verbs(t))
		}
	}
}

// Catches a mask that systemd has yet to read hiding that it holds qrouton's unit.
func TestAStopReachesQroutonsUnitBehindANewMask(t *testing.T) {
	fake := newSystemd(t)
	fake.link(t, os.DevNull)
	fake.show(t, "LoadState=loaded", "ActiveState=active", "FragmentPath="+fake.unit, "UnsetEnvironment="+overrideEnvVars,
		"ExecStart={ path=/q ; argv[]=/q internal daemon ; ignore_errors=no }")
	if err := Stop(t.Context()); err != nil || !slices.Equal(fake.verbs(t), []string{"stop"}) {
		t.Fatalf("stop = %v, and systemd was told to %v", err, fake.verbs(t))
	}
}

// Catches a newer build leaving its old unit in place, and systemd running the
// unit as it was before the rewrite.
func TestEnablingRewritesQroutonsOwnUnitThenReloads(t *testing.T) {
	fake := newSystemd(t)
	t.Setenv("XDG_CONFIG_HOME", "/somewhere/else")
	fake.write(t, unitMark+"\n[Service]\nExecStart=/old/qrouton internal daemon\n")
	if err := Enable(t.Context(), "/usr/bin/qrouton"); err != nil {
		t.Fatal(err)
	}
	want, _ := unit{binary: "/usr/bin/qrouton", configHome: "/somewhere/else"}.render()
	if body, err := os.ReadFile(fake.unit); err != nil || string(body) != want {
		t.Fatalf("the unit is %v\n%s", err, body)
	}
	if verbs := fake.verbs(t); !slices.Equal(verbs, []string{"daemon-reload", "enable"}) {
		t.Fatalf("systemd was told to %v", verbs)
	}
}

// Catches success reported for a unit that systemd never read, as when it looks
// for units in another folder, or that it did not enable.
func TestEnablingFailsWhenSystemdDoesNotTakeTheUnit(t *testing.T) {
	for name, state := range map[string]string{"not found": "LoadState=not-found", "not enabled": "UnitFileState=disabled\nFragmentPath=UNIT"} {
		fake := newSystemd(t)
		script := "#!/bin/sh\n[ \"$2\" = show ] && echo '" + strings.ReplaceAll(state, "UNIT", fake.unit) + "'\nexit 0\n"
		if err := os.WriteFile(os.Getenv(FakeSystemctlEnvVar), []byte(script), 0o755); err != nil {
			t.Fatal(err)
		}
		if err := Enable(t.Context(), "/usr/bin/qrouton"); !errors.Is(err, ErrNotLoaded) {
			t.Errorf("enabling a unit that was %s = %v", name, err)
		}
	}
}

// Catches a restart that waits for the daemon asking for it, and one that uses
// up the limit meant for crashes.
func TestARestartIsQueuedAndDoesNotCountAsACrash(t *testing.T) {
	fake := newSystemd(t)
	if err := Restart(t.Context()); err != nil {
		t.Fatal(err)
	}
	body, _ := os.ReadFile(fake.calls)
	if string(body) != "--user reset-failed qrouton.service\n--user restart --no-block qrouton.service\n" {
		t.Fatalf("systemd was told\n%s", body)
	}
}

// Catches a machine with no user manager read as one whose service is off, and
// a wait there that never ends.
func TestAMachineWithNoUserManagerHasNothingToWaitFor(t *testing.T) {
	if _, err := Query(t.Context()); !errors.Is(err, ErrNoManager) || !strings.Contains(err.Error(), "No medium found") {
		t.Fatalf("query = %v", err)
	}
	if s, err := Settle(t.Context(), func(State) bool { return false }); err != nil || s.Manager {
		t.Fatalf("settling = %+v, %v", s, err)
	}
	t.Setenv(FakeSystemctlEnvVar, "/nonexistent/systemctl")
	if _, err := Query(t.Context()); !errors.Is(err, ErrNoManager) {
		t.Fatalf("query with no systemctl = %v", err)
	}
}

// Catches a wait that outlives its limit, and one that ends too soon.
func TestSettlingWaitsForAnAnswerOrTheLimit(t *testing.T) {
	newSystemd(t)
	asked := 0
	if _, err := Settle(t.Context(), func(State) bool { asked++; return asked == 3 }); err != nil || asked != 3 {
		t.Fatalf("settled after %d answers, %v", asked, err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 300*time.Millisecond)
	defer cancel()
	if _, err := Settle(ctx, func(State) bool { return false }); !errors.Is(err, context.DeadlineExceeded) {
		t.Fatalf("an endless wait = %v", err)
	}
}

// Catches a possess whose folders differ being handed to the service, and one
// that names the default folder being kept from it.
func TestTheServiceIsUsedOnlyForTheSameProgramAndFolders(t *testing.T) {
	s := State{Binary: "/usr/bin/qrouton", CacheHome: "/cache"}
	for _, tc := range []struct {
		bin, config, cache string
		want               bool
	}{
		{"/usr/bin/qrouton", "", "/cache", true},
		{"/usr/bin/qrouton", "/home/me/.config/", "/cache", true},
		{"/usr/bin/qrouton", "/other", "/cache", false},
		{"/usr/bin/qrouton", "", "", false},
		{"/other/qrouton", "", "/cache", false},
	} {
		if got := s.Runs(tc.bin, tc.config, tc.cache, "/home/me"); got != tc.want {
			t.Errorf("Runs(%q, %q, %q) = %v", tc.bin, tc.config, tc.cache, got)
		}
	}
}
