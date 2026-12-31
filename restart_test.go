package main

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	v1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/workbench"
	"google.golang.org/grpc"
)

// upgrade is a host whose daemon runs 1.0.0 from a program that a test can
// replace. Its runner lists its pid and arguments, and any earlier runner of that
// session still alive.
type upgrade struct {
	*host
	bin, runs, overlaps string
}

func newUpgrade(t *testing.T) *upgrade {
	t.Helper()
	h := newHost(t)
	if sockets, err := workbench.SocketDirectory(); err != nil || !strings.HasPrefix(sockets, h.sockets+string(filepath.Separator)) {
		t.Fatalf("a restart here would reach %s, %v", sockets, err)
	}
	dir := t.TempDir()
	up := &upgrade{host: h, bin: filepath.Join(dir, appName), runs: filepath.Join(dir, "runs"), overlaps: filepath.Join(dir, "overlaps")}
	if err := os.Link(h.ports.bin, up.bin); err != nil {
		t.Fatal(err)
	}
	h.ports.bin = up.bin
	t.Setenv(versionEnvVar, "1.0.0")
	runner := filepath.Join(dir, "runner")
	script(t, runner, fmt.Sprintf(`slug=${PWD##*/}
runs=%[1]q
for file in "$runs"/*.run; do
	[ -f "$file" ] || continue
	read -r pid ran _ < "$file"
	[ "$ran" = "$slug" ] && kill -0 "$pid" 2>/dev/null && echo "$slug $pid" >> %[2]q
done
printf '%%s\n' "$$ $slug $QR_SECRET $*" > "$runs/$$.tmp" && mv "$runs/$$.tmp" "$runs/$$.run"
exec sleep 300`, up.runs, up.overlaps))
	if err := os.Mkdir(up.runs, 0o700); err != nil {
		t.Fatal(err)
	}
	h.save(t, &config.Config{Root: h.root, Welcomed: true, Launch: map[string][]string{"codex": {runner}}})
	return up
}

func script(t *testing.T, path, body string) {
	t.Helper()
	if err := os.WriteFile(path, []byte("#!/bin/sh\n"+body+"\n"), 0o755); err != nil {
		t.Fatal(err)
	}
}

// install replaces the program as a package manager does.
func (up *upgrade) install(t *testing.T, body string) {
	t.Helper()
	script(t, up.bin+".new", body)
	if err := os.Rename(up.bin+".new", up.bin); err != nil {
		t.Fatal(err)
	}
}

// installRelease installs this test binary as another release.
func (up *upgrade) installRelease(t *testing.T, version string) {
	t.Helper()
	own, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	up.install(t, fmt.Sprintf("%s=%s exec %q \"$@\"", versionEnvVar, version, own))
}

type agentRun struct {
	pid                int
	slug, secret, argv string
}

func (up *upgrade) ran(t *testing.T) (runs []agentRun) {
	t.Helper()
	files, err := os.ReadDir(up.runs)
	if err != nil {
		t.Fatal(err)
	}
	for _, file := range files {
		if filepath.Ext(file.Name()) != ".run" {
			continue
		}
		body, err := os.ReadFile(filepath.Join(up.runs, file.Name()))
		if err != nil {
			t.Fatal(err)
		}
		line := string(body)
		fields := strings.SplitN(strings.TrimSpace(line), " ", 4)
		pid, err := strconv.Atoi(fields[0])
		if err != nil || len(fields) != 4 {
			t.Fatalf("the runner wrote %q", line)
		}
		runs = append(runs, agentRun{pid, fields[1], fields[2], fields[3]})
	}
	return runs
}

// Runners publish complete records independently, in no particular order.
func (up *upgrade) since(t *testing.T, before []agentRun) []agentRun {
	t.Helper()
	return slices.DeleteFunc(up.ran(t), func(run agentRun) bool {
		return slices.Contains(before, run)
	})
}

// starts makes a session, unless it is the fixture's own, and starts its agent.
func (up *upgrade) starts(t *testing.T, socket string, slugs ...string) []agentRun {
	t.Helper()
	conn, before := up.window(t, socket), up.ran(t)
	for _, slug := range slugs {
		if dir := filepath.Join(up.root, slug); slug != "octopus" {
			if err := errors.Join(os.Mkdir(dir, 0o755), session.WriteManifest(dir, session.Manifest{Slug: slug, Mode: session.ModeAssistant, Runner: "codex"})); err != nil {
				t.Fatal(err)
			}
		}
		up.runSession(t, conn, slug)
	}
	eventually(t, "every agent", func() bool { return len(up.ran(t)) == len(before)+len(slugs) })
	return up.since(t, before)
}

func (up *upgrade) restart(t *testing.T, args ...string) (report restartReport, out string, err error) {
	t.Helper()
	out, err = up.run(append([]string{possessRestartName, "--" + jsonFlag}, args...)...)
	if decoded := json.Unmarshal([]byte(out), &report); decoded != nil {
		t.Errorf("restart printed %q, %v, and returned %v", out, decoded, err)
	}
	return report, out, err
}

func (up *upgrade) reopenList() string {
	return filepath.Join(filepath.Dir(up.descriptor()), "reopen.json")
}

func absent(path string) bool {
	_, err := os.Lstat(path)
	return errors.Is(err, os.ErrNotExist)
}

// Catches a restart that ends work nobody said to end, loses a conversation or a
// session in silence, starts a runner beside its old one, lets one session hold
// up the rest, or writes the environment anywhere.
func TestRestartMovesABusyDaemonAndReopensItsSessions(t *testing.T) {
	const secret = "marker-5f1c"
	t.Setenv("QR_SECRET", secret)
	up := newUpgrade(t)
	old := up.start(t)
	before := up.starts(t, old, "broken", "octopus", "kraken")
	if err := os.Rename(filepath.Join(up.root, "broken", "qrouton.json"), filepath.Join(up.root, "broken", "gone")); err != nil {
		t.Fatal(err)
	}
	up.installRelease(t, "2.0.0")

	report, _, err := up.restart(t)
	if err == nil || report.Result != workbench.RestartRefused || report.Reason != errRestartBusy.Error() {
		t.Fatalf("a restart over running agents = %+v, %v", report, err)
	}
	if found, ok := up.ports.Find(); !ok || found != old || gone(before[1].pid) || !absent(up.reopenList()) {
		t.Fatalf("a refused restart left %s, %v, agent gone %v", found, ok, gone(before[1].pid))
	}

	conn := up.window(t, old)
	rail := func(conn grpc.ClientConnInterface) (slugs []string) {
		t.Helper()
		snap, err := v1.NewEventServiceClient(conn).Snapshot(t.Context(), &v1.EventServiceSnapshotRequest{})
		if err != nil {
			t.Fatal(err)
		}
		for _, row := range snap.GetChrome().GetSessions() {
			slugs = append(slugs, row.GetSlug())
		}
		return slugs
	}
	eventually(t, "both sessions in the rail", func() bool { return len(rail(conn)) == 2 })
	kept := rail(conn)
	slices.Reverse(kept)
	if _, err := v1.NewSessionServiceClient(conn).Reorder(t.Context(), &v1.SessionServiceReorderRequest{Slug: kept[0], TargetSlug: kept[1]}); err != nil {
		t.Fatal(err)
	}
	report, out, err := up.restart(t, "--"+forceFlag)
	if err != nil || report.Result != workbench.RestartDone || report.Build != "2.0.0" {
		t.Fatalf("a forced restart = %+v, %v", report, err)
	}
	if len(report.Unopened) != 1 || !strings.HasPrefix(report.Unopened[0], "broken: ") {
		t.Fatalf("sessions said not to have reopened: %q", report.Unopened)
	}
	next, ok := up.ports.Find()
	if !ok || next == old || workbench.Answered(old) || !absent(up.reopenList()) {
		t.Fatalf("after the restart %s, %v is published and the old daemon answers %v", next, ok, workbench.Answered(old))
	}
	eventually(t, "the agents to come back", func() bool { return len(up.ran(t)) == 5 })
	conn = up.window(t, next)
	eventually(t, "the sessions in the order they were dragged to", func() bool { return slices.Equal(rail(conn), kept) })
	for _, run := range up.since(t, before) {
		if run.slug == "broken" || !strings.Contains(run.argv, "resume") || run.secret != secret {
			t.Fatalf("%s came back with %q", run.slug, run.argv)
		}
	}
	for _, run := range before {
		if !gone(run.pid) {
			t.Fatalf("the old agent of %s still runs", run.slug)
		}
	}
	if !absent(up.overlaps) {
		body, _ := os.ReadFile(up.overlaps)
		t.Fatalf("two agents ran at once: %s", body)
	}

	if strings.Contains(out, secret) {
		t.Fatal("the command printed the environment")
	}
	for _, dir := range []string{up.sockets, os.Getenv("XDG_CACHE_HOME"), up.root} {
		if err := filepath.WalkDir(dir, func(path string, entry os.DirEntry, err error) error {
			// The daemon still writes here, so a file may go as it is read.
			if errors.Is(err, os.ErrNotExist) {
				return nil
			}
			if err != nil || !entry.Type().IsRegular() || filepath.Base(path) == appName {
				return err
			}
			body, err := os.ReadFile(path)
			if strings.Contains(string(body), secret) {
				return fmt.Errorf("%s holds the environment", path)
			}
			if errors.Is(err, os.ErrNotExist) {
				return nil
			}
			return err
		}); err != nil {
			t.Fatal(err)
		}
	}
}

// Catches a window sent back to the old install, which would replace the new daemon
// with its own, because nothing said that the update went to another folder.
func TestRestartNamesTheProgramThatTookOver(t *testing.T) {
	up := newUpgrade(t)
	up.start(t)
	other := filepath.Join(t.TempDir(), appName)
	if err := os.Link(up.bin, other); err != nil {
		t.Fatal(err)
	}
	up.install(t, fmt.Sprintf("%s=2.0.0 exec %q \"$@\"", versionEnvVar, other))
	want, err := filepath.EvalSymlinks(other)
	if err != nil {
		t.Fatal(err)
	}
	for _, result := range []string{workbench.RestartDone, workbench.RestartNothing} {
		if report, _, err := up.restart(t); err != nil || report.Result != result || report.Program != want {
			t.Fatalf("restart = %+v, %v, not %s from %s", report, err, result, want)
		}
	}
}

// Catches agents stopped for a build that cannot take over, and a list left behind
// that a later daemon would act on.
func TestRestartStopsNothingUnlessTheNewDaemonPublishes(t *testing.T) {
	up := newUpgrade(t)
	socket := up.start(t)
	agent := up.starts(t, socket, "octopus")[0]
	own, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	// Each of these is a build that would publish, if it were let.
	publishes := func(check, before string) string {
		return fmt.Sprintf("case \"$*\" in *--%s*) echo '%s'; exit;; esac\n%s\n%s=2.0.0 exec %q \"$@\"", checkFlag, check, before, versionEnvVar, own)
	}
	for name, body := range map[string]string{
		"cannot reopen":         publishes(`{"build":"2.0.0","protocol":2}`, ""),
		"cannot read the list":  publishes(`{"build":"2.0.0","protocol":2,"reopens":true}`, fmt.Sprintf("echo '{' > %q", up.reopenList())),
		"finds no list":         publishes(`{"build":"2.0.0","protocol":2,"reopens":true}`, fmt.Sprintf("rm -f %q", up.reopenList())),
		"is half installed":     publishes(`{"build":"2.0.0","protocol":2,"reopens":true,"unfinished":true}`, ""),
		"cannot start":          "echo no >&2; exit 1",
		"passes, then dies":     `[ "$1" = ` + launch.InternalCommand + " ] && { " + `echo '{"build":"2.0.0","protocol":2,"reopens":true}'` + "; exit; }; exit 1",
		"is before the check":   "echo \"" + noSuchDaemonCommand + "\" >&2; exit 3",
		"publishes nothing yet": `[ "$1" = ` + launch.InternalCommand + " ] && { " + `echo '{"build":"2.0.0","protocol":2,"reopens":true}'` + "; exit; }; sleep 1; exit 1",
	} {
		up.install(t, body)
		report, _, err := up.restart(t, "--"+forceFlag)
		if err == nil || report.Result != workbench.RestartUnusable || report.Reason == "" {
			t.Errorf("%s: %+v, %v", name, report, err)
		}
		if gone(agent.pid) || len(up.ran(t)) != 1 || !absent(up.reopenList()) {
			t.Fatalf("%s: agent gone %v, list left %v", name, gone(agent.pid), !absent(up.reopenList()))
		}
	}
	if found, ok := up.ports.Find(); !ok || found != socket {
		t.Fatalf("%s, %v is published", found, ok)
	}
	up.starts(t, socket, "later")
}

// Catches two restarts at once stopping the agents twice, and the second one
// answering while the first one's sessions still cannot be opened.
func TestRestartsAtOnceHandOverOnce(t *testing.T) {
	up := newUpgrade(t)
	before := up.starts(t, up.start(t), "broken", "octopus")
	if err := os.Rename(filepath.Join(up.root, "broken", "qrouton.json"), filepath.Join(up.root, "broken", "gone")); err != nil {
		t.Fatal(err)
	}
	up.installRelease(t, "2.0.0")
	own, err := os.Executable()
	if err != nil {
		t.Fatal(err)
	}
	results := make([]string, 2)
	var asking sync.WaitGroup
	for i := range results {
		asking.Go(func() {
			var report restartReport
			out, err := exec.Command(own, possessName, possessRestartName, "--"+forceFlag, "--"+jsonFlag).Output()
			if err := errors.Join(err, json.Unmarshal(out, &report)); err != nil {
				t.Errorf("restart printed %q, %v", out, err)
			}
			results[i] = report.Result
			if len(report.Unopened) != 1 {
				t.Errorf("the restart that ended in %q waited for %q", report.Result, report.Unopened)
			}
		})
	}
	asking.Wait()
	if got := strings.Join(results, " "); got != workbench.RestartDone+" "+workbench.RestartNothing && got != workbench.RestartNothing+" "+workbench.RestartDone {
		t.Fatalf("two restarts at once = %s", got)
	}
	eventually(t, "the agent to come back", func() bool { return len(up.ran(t)) >= 3 })
	if runs := up.since(t, before); len(runs) != 1 || gone(runs[0].pid) {
		t.Fatalf("the agent restarted %d times", len(runs))
	}
}

// Catches a user left with "unknown workbench operation" by a daemon from before
// restart, and one told that something failed when no daemon runs.
func TestRestartExplainsADaemonThatCannot(t *testing.T) {
	h := newHost(t)
	if out, err := h.run(possessRestartName, "--"+forceFlag); err != nil || !strings.Contains(out, nothingToStop) {
		t.Fatalf("restarting nothing = %q, %v", out, err)
	}
	serveOldDaemon(t)
	if _, err := h.run(possessRestartName, "--"+forceFlag); err == nil || err.Error() != errTooOldToRestart.Error() {
		t.Fatalf("restarting an old daemon = %v", err)
	}
}

// Catches a restart that ends a daemon which systemd runs.
func TestRestartLeavesAManagedDaemonAlone(t *testing.T) {
	d := newDaemon(workbenchPorts{cfg: &config.Config{Root: t.TempDir()}})
	d.managed = true
	answer, then := d.restart(workbench.RestartRequest{Force: true})
	if answer.Result != workbench.RestartRefused || answer.Reason != errRestartManaged.Error() || then != nil {
		t.Fatalf("a managed daemon answered %+v", answer)
	}
}

// Catches a restart that stops agents whose sessions the new daemon cannot find,
// because the sessions folder changed while they ran.
func TestRestartRefusesWhileANewSessionsFolderWaits(t *testing.T) {
	up := newUpgrade(t)
	agent := up.starts(t, up.start(t), "octopus")[0]
	up.installRelease(t, "2.0.0")
	settings, err := config.ReadFile()
	if err != nil {
		t.Fatal(err)
	}
	settings.Root = t.TempDir()
	up.save(t, settings)
	report, _, err := up.restart(t, "--"+forceFlag)
	if err == nil || report.Result != workbench.RestartRefused || report.Reason != errRestartRootMoves.Error() || gone(agent.pid) {
		t.Fatalf("restart = %+v, %v, agent gone %v", report, err, gone(agent.pid))
	}
}

// Catches sessions of another sessions folder started because their names match.
func TestSessionsReopenOnlyInTheFolderTheyRanIn(t *testing.T) {
	up := newUpgrade(t)
	list := workbench.ReopenList{Socket: "/gone.sock", Root: t.TempDir(), Written: time.Now(), Sessions: []string{"octopus"}}
	if err := workbench.SaveReopen(list); err != nil {
		t.Fatal(err)
	}
	if status, known := awaitReopened(t.Context(), up.start(t)); !known || len(status.Unopened) != 0 || len(up.ran(t)) != 0 || absent(up.reopenList()) {
		t.Fatalf("another folder's list: unopened %q, %v, ran %v, list gone %v", status.Unopened, known, up.ran(t), absent(up.reopenList()))
	}
	if _, err := up.run(possessStopName); err != nil {
		t.Fatal(err)
	}
	// The daemon records the real path, which on macOS is not the one TempDir gives.
	root, err := filepath.EvalSymlinks(up.root)
	list.Root = root
	if err := errors.Join(err, workbench.SaveReopen(list)); err != nil {
		t.Fatal(err)
	}
	if out, err := up.run(); err != nil {
		t.Fatalf("possess = %q, %v", out, err)
	}
	eventually(t, "the session's own folder to reopen it", func() bool { return len(up.ran(t)) == 1 })
}

// Catches a forced stop whose agents come back at the next launch.
func TestAForcedStopForgetsTheSessionsToReopen(t *testing.T) {
	up := newUpgrade(t)
	up.start(t)
	if err := workbench.SaveReopen(workbench.ReopenList{Socket: "/gone.sock", Written: time.Now(), Sessions: []string{"octopus"}}); err != nil {
		t.Fatal(err)
	}
	if _, err := up.run(possessStopName, "--"+forceFlag); err != nil || !absent(up.reopenList()) {
		t.Fatalf("a forced stop = %v, list left %v", err, !absent(up.reopenList()))
	}
}

// Catches a restart reported as complete when the new daemon went before it had
// tried every session.
func TestSessionsAreUnconfirmedOnceTheNewDaemonGoes(t *testing.T) {
	up := newUpgrade(t)
	socket := up.start(t)
	if _, known := awaitReopened(t.Context(), socket); !known {
		t.Fatal("a daemon with nothing to reopen did not say so")
	}
	if _, err := up.run(possessStopName); err != nil {
		t.Fatal(err)
	}
	if _, known := awaitReopened(t.Context(), socket); known {
		t.Fatal("a daemon that has gone passed for one that reopened everything")
	}
}
