package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/service"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// installed is a watch over stand-in programs, and what it last reported.
type installed struct {
	*installWatch
	runs           string
	build, problem string
}

// answers is a stand-in's body that names a build.
func answers(build string) string {
	return fmt.Sprintf(`echo '{"build":%q,"protocol":%d}'`, build, api.ProtocolVersion)
}

func watchStandIn(t *testing.T, running string) *installed {
	t.Helper()
	dir := t.TempDir()
	in := &installed{runs: filepath.Join(dir, "runs")}
	in.write(t, filepath.Join(dir, appName), answers(running))
	in.installWatch = watchInstall(filepath.Join(dir, appName), running)
	return in
}

func (in *installed) write(t *testing.T, path, body string) {
	t.Helper()
	if err := os.WriteFile(path, []byte("#!/bin/sh\necho >> "+in.runs+"\n"+body+"\n"), 0o755); err != nil {
		t.Fatal(err)
	}
}

// replace installs a program as a package manager does.
func (in *installed) replace(t *testing.T, body string) {
	t.Helper()
	in.write(t, in.own+".new", body)
	if err := os.Rename(in.own+".new", in.own); err != nil {
		t.Fatal(err)
	}
}

func (in *installed) ran() int {
	body, _ := os.ReadFile(in.runs)
	return strings.Count(string(body), "\n")
}

// expect ticks once and compares what has been reported.
func (in *installed) expect(t *testing.T, when, build, problem string) {
	t.Helper()
	in.look(t.Context(), func(build, problem string) { in.build, in.problem = build, problem })
	if in.build != build || in.problem != problem {
		t.Fatalf("%s: reported %q, %q; want %q, %q", when, in.build, in.problem, build, problem)
	}
}

func (in *installed) refuse(bin, build string) {
	in.launched(bin, build, func(build, problem string) { in.build, in.problem = build, problem })
}

// Catches an install that goes unnoticed, is reported before it has settled, or
// is checked again on every tick. A downgrade is an install too.
func TestInstalledBuildIsReportedOnceItSettles(t *testing.T) {
	for _, next := range []string{"2.0.0", "1.0.0"} {
		in := watchStandIn(t, "1.5.0")
		in.expect(t, "before the install", "", "")
		in.replace(t, answers(next))
		in.expect(t, "the first reading", "", "")
		for range 3 {
			in.expect(t, "a settled install", next, "")
		}
		if in.ran() != 1 {
			t.Fatalf("one install was checked %d times", in.ran())
		}
		in.replace(t, answers("3.0.0"))
		in.expect(t, "another install on top", "", "")
		in.expect(t, "that one settled", "3.0.0", "")
	}
}

// Catches a report of a program that is missing or partly written.
func TestInstalledBuildWaitsForASlowRewrite(t *testing.T) {
	in := watchStandIn(t, "1.0.0")
	if err := os.Remove(in.bin); err != nil {
		t.Fatal(err)
	}
	for range 3 {
		in.expect(t, "deleted", "", "")
	}
	for part := range 3 {
		in.write(t, in.bin, answers("partial")+strings.Repeat("\n#", part))
		in.expect(t, "still being written", "", "")
	}
	if in.ran() != 0 {
		t.Fatal("ran a program that was still being written")
	}
	in.write(t, in.bin, answers("2.0.0"))
	in.expect(t, "the last write", "", "")
	in.expect(t, "settled", "2.0.0", "")
}

// Catches a verdict on files that were replaced while it was being reached.
func TestInstalledBuildThatChangesDuringItsCheckIsNotReported(t *testing.T) {
	in := watchStandIn(t, "1.0.0")
	in.replace(t, answers("2.0.0")+"\necho '#' >> \"$0\"")
	in.expect(t, "the first reading", "", "")
	in.expect(t, "changed as it was checked", "", "")
	if in.ran() != 1 {
		t.Fatalf("ran %d times, want once", in.ran())
	}
}

// Catches an offer to restart into the build already running.
func TestInstalledBuildThatIsTheOneRunningIsNotReported(t *testing.T) {
	in := watchStandIn(t, "1.0.0")
	in.replace(t, answers("1.0.0"))
	in.expect(t, "the first reading", "", "")
	in.expect(t, "the same build again", "", "")
	if in.ran() != 1 {
		t.Fatal("the copy was never asked which build it is")
	}
}

// Catches a build that cannot start offered as ready, or a problem that outlives
// its fix.
func TestInstalledBuildThatCannotStartSaysWhyUntilItIsFixed(t *testing.T) {
	for body, want := range map[string][2]string{
		answers("2.0.0") + "\necho 'a log line' >&2; echo 'qrouton: no room' >&2; exit 1": {"2.0.0", "no room"},
		"echo 'panic: boom' >&2; echo 'goroutine 1' >&2; exit 2":                          {"", "panic: boom"},
		"exit 1": {"", "exit status 1"},
	} {
		in := watchStandIn(t, "1.0.0")
		in.replace(t, body)
		in.expect(t, "the first reading", "", "")
		in.expect(t, "broken", want[0], want[1])
		in.replace(t, answers("2.0.0"))
		in.expect(t, "the fix arrives", "", "")
		in.expect(t, "fixed", "2.0.0", "")
	}
}

// Catches an error that outlives its cause, when the repair leaves the program as
// it was, such as its permissions or config.json.
func TestInstalledBuildThatIsRepairedInPlaceRecovers(t *testing.T) {
	in := watchStandIn(t, "1.0.0")
	broken := filepath.Join(filepath.Dir(in.bin), "broken")
	if err := os.WriteFile(broken, nil, 0o600); err != nil {
		t.Fatal(err)
	}
	in.replace(t, answers("2.0.0")+"\n[ ! -e "+broken+" ] || { echo 'bad config' >&2; exit 1; }")
	in.expect(t, "the first reading", "", "")
	for range 3 {
		in.expect(t, "broken", "2.0.0", "bad config")
	}
	if in.ran() != 1 {
		t.Fatalf("a failure was checked %d times before its wait was over", in.ran())
	}
	if err := os.Remove(broken); err != nil {
		t.Fatal(err)
	}
	in.retryAt = time.Now()
	in.expect(t, "repaired", "2.0.0", "")
	in.expect(t, "still repaired", "2.0.0", "")
	if in.ran() != 2 {
		t.Fatalf("a repaired build was checked %d times, want 2", in.ran())
	}
}

// Catches a release with no startup check reported as broken, or asked on every tick.
func TestInstalledBuildFromBeforeTheCheckIsNotOffered(t *testing.T) {
	in := newInstall(t)
	out, err := exec.Command(in.ports.bin, launch.InternalCommand, "nosuch").CombinedOutput()
	if err == nil || !strings.Contains(string(out), strings.ReplaceAll(noSuchDaemonCommand, "daemon", "nosuch")) {
		t.Fatalf("a command that is not there said %q, %v", out, err)
	}
	for _, body := range []string{fmt.Sprintf("echo %q >&2; exit 3", noSuchDaemonCommand), "echo 'qrouton daemon: ready to start'"} {
		old := watchStandIn(t, "1.0.0")
		old.replace(t, body)
		for range 4 {
			old.expect(t, "an old release", "", "")
		}
		if old.ran() != 1 {
			t.Fatalf("asked %d times", old.ran())
		}
	}
}

// Catches a daemon that runs a program macOS has not let the user open, or that
// forgets one the user has.
func TestInstalledBuildThatIsUnopenedWaitsForItsLaunch(t *testing.T) {
	previous := unopened
	t.Cleanup(func() { unopened = previous })
	for _, marked := range []string{appName, windowName} {
		unopened = func(path string) bool { return filepath.Base(path) == marked }
		in := watchStandIn(t, "1.0.0")
		in.write(t, filepath.Join(filepath.Dir(in.bin), windowName), "exit 1")
		in.replace(t, answers("2.0.0"))
		for range 3 {
			in.expect(t, "marked", "", "")
		}
		in.refuse(in.bin, "2.0.0")
		in.expect(t, "opened by the user", "2.0.0", "")
		in.replace(t, answers("3.0.0"))
		for range 3 {
			in.expect(t, "marked again", "", "")
		}
		if in.ran() != 0 {
			t.Fatal("ran a marked program")
		}
	}
}

// Catches a refused launch vouching for a build that fails its check or is only
// half installed, and one that hides later installs at the daemon's own path.
func TestInstalledBuildThatWasRefusedIsCheckedToo(t *testing.T) {
	in := watchStandIn(t, "1.0.0")
	broken := answers("2.0.0") + "\necho 'qrouton: no room' >&2; exit 1"
	in.replace(t, broken)
	in.expect(t, "the first reading", "", "")
	in.expect(t, "broken", "2.0.0", "no room")
	in.refuse(in.bin, "2.0.0")
	in.expect(t, "launched all the same", "2.0.0", "no room")

	elsewhere := filepath.Join(t.TempDir(), appName)
	in.write(t, elsewhere, fmt.Sprintf(`echo '{"build":"3.0.0","protocol":%d,"unfinished":true}'`, api.ProtocolVersion))
	in.refuse(elsewhere, "3.0.0")
	in.expect(t, "launched from half an install", "", "")
	in.write(t, elsewhere, answers("3.0.0"))
	in.expect(t, "the other half arrives", "", "")
	in.expect(t, "whole", "3.0.0", "")

	in.replace(t, answers("4.0.0"))
	in.expect(t, "an install at the daemon's own path", "", "")
	in.expect(t, "that one settled", "4.0.0", "")

	in.refuse(elsewhere, "3.0.0")
	in.expect(t, "launched from elsewhere again", "3.0.0", "")
	if err := os.Remove(elsewhere); err != nil {
		t.Fatal(err)
	}
	in.expect(t, "gone from there", "", "")
	in.expect(t, "back at the daemon's own path", "4.0.0", "")

	in.replace(t, answers("5.0.0"))
	in.write(t, elsewhere, answers("3.0.0"))
	in.refuse(elsewhere, "3.0.0")
	in.expect(t, "launched before the install was seen", "", "")
	in.expect(t, "the install", "5.0.0", "")
}

// Catches a busy daemon that turns a build away and forgets it, and a status that
// keeps it to itself.
func TestInstalledBuildIsWhatABusyDaemonRefused(t *testing.T) {
	h := newHost(t)
	socket := h.start(t)
	h.runAgent(t, h.window(t, socket))
	launchedEnv(t, h.records, 0)
	h.ports.bin = h.tool(t, "elsewhere", answers("2.0.0"))
	if answer := h.present(t, socket, "2.0.0"); answer.Replaced {
		t.Fatalf("a busy daemon answered %+v", answer)
	}
	var out string
	var err error
	eventually(t, "the refused build to be checked", func() bool {
		if out, err = h.run(possessStatusName); err != nil {
			t.Fatal(err)
		}
		return strings.Contains(out, fmt.Sprintf(installedFormat, "2.0.0"))
	})
	out, err = h.run(possessStatusName, "--"+jsonFlag)
	var found daemonReport
	if err := errors.Join(err, json.Unmarshal([]byte(out), &found)); err != nil {
		t.Fatalf("status = %q, %v", out, err)
	}
	if found.Daemon != daemonStateRunning || found.Installed != "2.0.0" || found.Build != api.Build("") || found.Windows != 1 || found.Working == nil || !*found.Working {
		t.Fatalf("status = %s", out)
	}
}

// Catches a daemon that never looks, and a status without the reason.
func TestInstalledBuildReachesStatusFromTheDaemonsOwnTick(t *testing.T) {
	previous := restoreInterval
	restoreInterval = 20 * time.Millisecond
	t.Cleanup(func() { restoreInterval = previous })
	d, _ := presented(t, launch.WorkbenchSpec{})
	body := "#!/bin/sh\n" + answers("2.0.0") + "\necho 'qrouton: no room' >&2; exit 1\n"
	if err := errors.Join(os.WriteFile(d.ports.bin+".new", []byte(body), 0o755), os.Rename(d.ports.bin+".new", d.ports.bin)); err != nil {
		t.Fatal(err)
	}
	var out strings.Builder
	eventually(t, "the install to be noticed", func() bool {
		found, err := findDaemon(t.Context())
		if err != nil {
			t.Fatal(err)
		}
		out.Reset()
		found.write(&out)
		return strings.Contains(out.String(), "installed")
	})
	if want := fmt.Sprintf(installedUnfitFormat, "2.0.0", "no room"); !strings.Contains(out.String(), want) {
		t.Fatalf("status = %q, want %q", out.String(), want)
	}
}

// check runs the startup check of this build in a process of its own.
func (in *install) check(t *testing.T) (checkAnswer, error) {
	t.Helper()
	return checkBuild(t.Context(), in.ports.bin)
}

// settled is everything but when the socket directory last held something else.
func settled(t *testing.T, h *host, roots ...string) string {
	t.Helper()
	_, err := workbench.SocketDirectory()
	if err := errors.Join(err, os.Chtimes(filepath.Dir(h.descriptor()), time.Time{}, time.Unix(0, 0))); err != nil {
		t.Fatal(err)
	}
	return everything(t, roots...)
}

// Catches a rehearsal that publishes, tidies, starts or stops anything beside a
// daemon at work.
func TestRehearsalLeavesALiveDaemonAlone(t *testing.T) {
	h := newHost(t)
	cfg, err := config.ReadFile()
	if err != nil {
		t.Fatal(err)
	}
	cfg.BrowserStart = config.BrowserStart{Origins: []string{"https://example.com"}, Port: freePort(t)}
	h.save(t, cfg)
	socket := h.start(t)
	h.runAgent(t, h.window(t, socket))
	launchedEnv(t, h.records, 0)
	daemon, agent := h.pid(t), agentPID(t)
	leftover := filepath.Join(childrenDir(), "another-build", appName)
	if err := errors.Join(os.MkdirAll(filepath.Dir(leftover), 0o755), os.WriteFile(leftover, nil, 0o755)); err != nil {
		t.Fatal(err)
	}
	h.loginShell(t, "exit 0")
	roots := []string{h.sockets, os.Getenv("XDG_CONFIG_HOME"), childrenDir(), h.records}
	before := settled(t, h, roots...)
	err = workbench.WithLaunchLock(func() error {
		// It would log that the live daemon holds the browser port, had it tried for that.
		limited, cancel := context.WithTimeout(t.Context(), processWait)
		defer cancel()
		out, err := exec.CommandContext(limited, h.ports.bin, launch.InternalCommand, service.DaemonSubcommand, "--"+checkFlag).CombinedOutput()
		if want := fmt.Sprintf(`{"build":%q,"protocol":%d,"reopens":true}`, api.Build(""), api.ProtocolVersion) + "\n"; string(out) != want {
			t.Errorf("the check said %q, want %q", out, want)
		}
		return err
	})
	if err != nil {
		t.Fatalf("the check beside a live daemon = %v", err)
	}
	if after := settled(t, h, roots...); after != before {
		t.Fatalf("the check changed\n%s\nto\n%s", before, after)
	}
	if h.pid(t) != daemon || gone(daemon) || agentPID(t) != agent || gone(agent) {
		t.Fatal("the check replaced the daemon or its agent")
	}
	if _, err := os.Stat(h.shellEnv); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("the check ran the login shell: %v", err)
	}
	if status, err := workbench.Status(t.Context(), socket); err != nil || !status.Working || status.Windows != 1 {
		t.Fatalf("after the check the daemon says %+v, %v", status, err)
	}
}

func freePort(t *testing.T) int {
	t.Helper()
	listener, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	defer listener.Close()
	return listener.Addr().(*net.TCPAddr).Port
}

// Catches a rehearsal that indexes thoughts, contacts Ollama, or asks git and
// GitHub about every session.
func TestRehearsalDoesNoBackgroundWork(t *testing.T) {
	h := newHost(t)
	opts := newDaemon(workbenchPorts{cfg: &config.Config{Root: h.root}}).rehearsalOptions()
	if !opts.Rehearsal || opts.Vault != nil || opts.Ollama != nil {
		t.Fatal("the rehearsal would do a daemon's background work")
	}
	cache := os.Getenv("XDG_CACHE_HOME")
	before := settled(t, h, cache, h.sockets)
	if _, err := h.check(t); err != nil {
		t.Fatal(err)
	}
	if after := settled(t, h, cache, h.sockets); after != before {
		t.Fatalf("the check changed\n%s\nto\n%s", before, after)
	}
}

// Catches a check too shallow to start the daemon's sockets, which this folder's
// name is too long for.
func TestRehearsalFailsWhenTheSocketsCannotStart(t *testing.T) {
	in := newInstall(t)
	long := filepath.Join(in.sockets, strings.Repeat("d", 100))
	t.Setenv(socketRootEnvVar, long)
	if answer, err := in.check(t); err == nil || answer.Build == "" {
		t.Fatalf("the check said %+v, %v", answer, err)
	}
}

// Catches a rehearsal that hangs and leaves its sockets behind.
func TestRehearsalThatHangsClearsUp(t *testing.T) {
	in := newInstall(t)
	if err := os.MkdirAll(filepath.Dir(config.PullsCachePath()), 0o755); err != nil {
		t.Fatal(err)
	}
	// Reading a pipe that nobody writes to never ends.
	if err := syscall.Mkfifo(config.PullsCachePath(), 0o600); err != nil {
		t.Fatal(err)
	}
	previous := daemonCheckWait
	daemonCheckWait = 2 * time.Second
	t.Cleanup(func() { daemonCheckWait = previous })
	if answer, err := in.check(t); !errors.Is(err, errCheckSlow) || answer.Build == "" {
		t.Fatalf("a check that hangs said %+v, %v", answer, err)
	}
	if left, _ := filepath.Glob(filepath.Join(in.sockets, "*", rehearsalDirPattern)); len(left) != 0 {
		t.Fatalf("the check left %q", left)
	}
}
