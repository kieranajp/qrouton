package main

import (
	"errors"
	"fmt"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/service"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/shellenv"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// prompt is how long something may take while the user's shell hangs.
const prompt = 2 * time.Second

// accountShell gives the account a shell whose startup files are body, and
// answers the file it leaves a line in each time it runs.
func (h *host) accountShell(t *testing.T, body string) (runs string) {
	t.Helper()
	dir := t.TempDir()
	runs = filepath.Join(dir, "runs")
	shell := filepath.Join(dir, "shell")
	for path, script := range map[string]string{
		shell:                        fmt.Sprintf("echo run >> %q\nfor answer; do :; done\n%s", runs, body),
		filepath.Join(dir, "getent"): fmt.Sprintf("echo 'me:x:%d:1::/:%s'", os.Getuid(), shell),
	} {
		if err := os.WriteFile(path, []byte("#!/bin/sh\n"+script+"\n"), 0o755); err != nil {
			t.Fatal(err)
		}
	}
	t.Setenv(shellenv.FakeAccountsEnvVar, dir)
	return runs
}

func ran(runs string) int {
	body, _ := os.ReadFile(runs)
	return strings.Count(string(body), "\n")
}

// startsAlone has systemd start the daemon with no launch, as at login, over a
// session that a dashboard would ask GitHub about.
func (h *host) startsAlone(t *testing.T, s *systemd) workbench.Discovery {
	t.Helper()
	h.tool(t, "gh", "exit 1")
	enabledAndStopped(t, h, s)
	if err := session.WriteManifest(filepath.Join(h.root, "octopus"), session.Manifest{Slug: "octopus", Mode: session.ModeAssistant, Runner: "codex", TicketURL: "https://linear.app/issue/LIF-2841",
		Repos: []session.ManifestRepo{{Org: "acme", Name: "api", Branch: "chore/octopus", Role: session.RepoRoleEditing}}}); err != nil {
		t.Fatal(err)
	}
	if err := service.Start(t.Context()); err != nil {
		t.Fatal(err)
	}
	return serving(t)
}

// Catches anything but an agent's own start waiting for a shell that hangs, and
// a daemon that runs the shell before something needs it.
func TestManagedEnvironmentWithAShellThatHangs(t *testing.T) {
	h, s := newManagedHost(t)
	runs := h.accountShell(t, "sleep 600")
	taken, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	port := taken.Addr().(*net.TCPAddr).Port
	_ = taken.Close()
	h.save(t, &config.Config{Root: h.root, Welcomed: true, Launch: map[string][]string{"codex": {recordingRunner(t, h.records)}},
		BrowserStart: config.BrowserStart{Origins: []string{"http://localhost:5173"}, Port: port}})
	token, err := config.BrowserToken()
	if err != nil {
		t.Fatal(err)
	}

	inTime := func(what string, do func() error) {
		t.Helper()
		began := time.Now()
		if err := do(); err != nil {
			t.Fatalf("%s = %v", what, err)
		}
		if took := time.Since(began); took > prompt {
			t.Errorf("%s took %v", what, took)
		}
	}
	// waits attaches a window, which is reason enough to run the shell, and asks
	// for things that need the environment. It answers as each is done.
	waits := func(d workbench.Discovery) (done chan error) {
		t.Helper()
		before := ran(runs)
		conn, _ := attachedAt(t, d)
		eventually(t, "the shell to run for the dashboard", func() bool { return ran(runs) > before })
		done = make(chan error, 2)
		go func() {
			_, err := qroutonv1.NewAssemblyServiceClient(conn).Runners(t.Context(), &qroutonv1.AssemblyServiceRunnersRequest{})
			done <- err
		}()
		// A save holds up launches while it looks for the editor.
		go func() {
			_, err := qroutonv1.NewSettingsServiceClient(conn).Save(t.Context(), &qroutonv1.SettingsServiceSaveRequest{
				Input: &qroutonv1.SettingsInput{Root: h.root, Editor: "sh", Chime: true, UiScale: 100}})
			done <- err
		}()
		return done
	}

	h.startsAlone(t, s)
	h.succeeds(t, possessStopName)
	s.await(t, "inactive")
	inTime("becoming ready", func() error { return service.Start(t.Context()) })
	d := serving(t)
	time.Sleep(500 * time.Millisecond)
	if n := ran(runs); n != 0 {
		t.Fatalf("the shell ran %d times before anything needed it", n)
	}

	done := waits(d)
	inTime("Hello", func() error { _, err := daemonHello(d.GRPC); return err })
	inTime("possess status", func() error { _, err := h.run(possessStatusName); return err })
	inTime("the browser's session list", func() error {
		req, err := http.NewRequestWithContext(t.Context(), http.MethodGet, fmt.Sprintf("http://127.0.0.1:%d/v1/sessions", port), nil)
		if err != nil {
			return err
		}
		req.Header.Set("X-Qrouton-Token", token)
		answer, err := http.DefaultClient.Do(req)
		if err != nil {
			return err
		}
		defer answer.Body.Close()
		if answer.StatusCode != http.StatusOK {
			return fmt.Errorf("status %s", answer.Status)
		}
		return nil
	})
	inTime("a ticket from a menu", func() error {
		_, err := workbench.OpenTicket(t.Context(), d.Socket, "https://linear.app/issue/LIF-2841", "")
		return err
	})
	if len(done) != 0 {
		t.Fatalf("nothing waited for the shell: %v", <-done)
	}
	inTime("a menu launch", func() error {
		_, err := workbench.Launch(t.Context(), d.Socket, workbench.LaunchRequest{Build: api.Build(version), Protocol: api.ProtocolVersion, Bin: h.ports.bin, Env: os.Environ()})
		return err
	})
	inTime("a terminal launch", func() error { h.present(t, d.Socket, api.Build(version)); return nil })
	inTime("what waited for the environment", func() error { <-done; <-done; return nil })

	// The ticket had its agent start once there was an environment.
	h.succeeds(t, possessStopName, "--"+forceFlag)
	s.await(t, "inactive")
	if err := service.Start(t.Context()); err != nil {
		t.Fatal(err)
	}
	done = waits(serving(t))
	inTime("possess stop", func() error { _, err := h.run(possessStopName); return err })
	<-done
	<-done

	s.await(t, "inactive")
	if err := service.Start(t.Context()); err != nil {
		t.Fatal(err)
	}
	done = waits(serving(t))
	inTime("systemctl stop", func() error { return service.Stop(t.Context()) })
	<-done
	<-done
}

// Catches an agent started by nobody's terminal without the tools of one, a menu
// launch taking them away again, and a terminal's launch being ignored.
func TestManagedEnvironmentComesFromTheShellUntilATerminalLaunches(t *testing.T) {
	h, s := newManagedHost(t)
	runs := h.accountShell(t, "echo noise\nexport QR_WHO=shell QR_SHELL=1\neval \"$answer\"")
	d := h.startsAlone(t, s)
	environment := func(slug string, n int) []string {
		t.Helper()
		dir := filepath.Join(h.root, slug)
		_ = os.Mkdir(dir, 0o755)
		if err := session.WriteManifest(dir, session.Manifest{Slug: slug, Mode: session.ModeAssistant, Runner: "codex"}); err != nil {
			t.Fatal(err)
		}
		conn, _ := attachedAt(t, d)
		h.runSession(t, conn, slug)
		return launchedEnv(t, h.records, n)
	}
	expect := func(env []string, has []string, lacks ...string) {
		t.Helper()
		for _, entry := range has {
			if !slices.Contains(env, entry) {
				t.Errorf("the agent lacks %s", entry)
			}
		}
		for _, name := range lacks {
			if slices.ContainsFunc(env, func(entry string) bool { return strings.HasPrefix(entry, name+"=") }) {
				t.Errorf("the agent was given %s", name)
			}
		}
	}
	expect(environment("first", 0), []string{"QR_WHO=shell", "QR_MANAGER=systemd", "XDG_CONFIG_HOME=" + os.Getenv("XDG_CONFIG_HOME")}, "INVOCATION_ID", "NOTIFY_SOCKET")
	menu := workbench.LaunchRequest{Build: api.Build(version), Protocol: api.ProtocolVersion, Bin: h.ports.bin, Env: append(os.Environ(), "QR_WHO=menu")}
	if _, err := workbench.Launch(t.Context(), d.Socket, menu); err != nil {
		t.Fatal(err)
	}
	expect(environment("second", 1), []string{"QR_WHO=shell"})
	t.Setenv("QR_WHO", "terminal")
	h.present(t, d.Socket, api.Build(version))
	expect(environment("third", 2), []string{"QR_WHO=terminal"}, "QR_SHELL")
	if n := ran(runs); n != 1 {
		t.Errorf("the shell ran %d times", n)
	}
}

// Catches an agent that cannot start because the shell is broken, and a PATH that
// lacks the places tools are installed in.
func TestManagedEnvironmentFallsBackWhenTheShellFails(t *testing.T) {
	h, s := newManagedHost(t)
	h.accountShell(t, "exit 3")
	d := h.startsAlone(t, s)
	conn, _ := attachedAt(t, d)
	h.runAgent(t, conn)
	env := launchedEnv(t, h.records, 0)
	path := ""
	for _, entry := range env {
		if value, ok := strings.CutPrefix(entry, pathEnvVar+"="); ok {
			path = value
		}
	}
	if !slices.Contains(env, "QR_MANAGER=systemd") || !strings.HasPrefix(path, h.manager) || !slices.Contains(filepath.SplitList(path), filepath.Join(os.Getenv("HOME"), ".local", "bin")) {
		t.Error("the agent was not given systemd's environment and the usual tool folders")
	}
	if journal, err := os.ReadFile(s.journal.Name()); err != nil || !strings.Contains(string(journal), "exit status 3") || strings.Contains(string(journal), h.manager) {
		t.Errorf("the journal = %q, %v", journal, err)
	}
}

// Catches a daemon that may not serve waiting out the shell before it says so, or
// taking a ticket or the browser port from the one that does.
func TestManagedEnvironmentIsNotWaitedForByADaemonThatCannotPublish(t *testing.T) {
	previous := workbench.SetSocketRootForTest(filepath.Dir(fixtureSocket(t)))
	t.Cleanup(func() { workbench.SetSocketRootForTest(previous) })
	socket, err := workbench.NewSocketPath()
	if err != nil {
		t.Fatal(err)
	}
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true, BrowserStart: config.BrowserStart{Origins: []string{"http://localhost:5173"}, Port: 1}}
	d := newDaemon(workbenchPorts{cfg: cfg, spec: launch.WorkbenchSpec{Socket: socket, Ticket: "https://linear.app/issue/LIF-2841"}})
	abandoned := false
	d.abandon = func() { abandoned = true }
	err = d.serve(t.Context(), core.Options{Root: cfg.Root, Config: cfg, Launcher: d.ports}, func(string, func() error) error { return workbench.ErrDaemonServing }, workbench.RestoreManaged)
	if !errors.Is(err, workbench.ErrDaemonServing) || !abandoned {
		t.Fatalf("serving = %v, with the wait abandoned %v", err, abandoned)
	}
	if ticket, _ := d.core.PendingTicket(); ticket != "" || d.browserPort != 0 {
		t.Fatalf("it took the ticket %q and the port %d", ticket, d.browserPort)
	}
}
