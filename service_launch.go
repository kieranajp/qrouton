package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/exec"
	"time"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/service"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// serviceWait outlasts a stopping daemon and the start that follows it.
var serviceWait = 45 * time.Second

// overtakenLimit is how often a launch lets a service that comes and goes beat it.
const overtakenLimit = 5

// serviceSettled reports whether a look for the daemon can be believed. One that
// is starting looks like an old qrouton, and systemd takes a moment to notice a crash.
func serviceSettled(s service.State) bool {
	if !s.Ours() {
		return true
	}
	d := discoverProcess()
	if d.GRPC != "" && !d.Managed {
		return true
	}
	return !s.Moving() && (!s.Running() || d.GRPC != "")
}

// withService holds the launch lock for fn, once systemd has finished whatever
// it was doing. It waits without the lock, so that a stop can cut the wait short.
//
// A login can still start the service after fn has looked for a daemon. fn runs
// again if the one it started lost to that, and so must do nothing twice.
func withService(ctx context.Context, fn func(service.State) error) error {
	for overtaken := 0; ; {
		if err := settleService(ctx); err != nil {
			return err
		}
		moved := false
		err := workbench.WithLaunchLockContext(ctx, func() error {
			state, err := service.Query(ctx)
			if err := ctx.Err(); err != nil {
				return err
			}
			if moved = errors.Is(err, service.ErrSlow) || !serviceSettled(state); moved {
				return nil
			}
			return fn(state)
		})
		if errors.Is(err, errOvertaken) && overtaken < overtakenLimit {
			overtaken++
			continue
		}
		if !moved {
			return err
		}
	}
}

func settleService(ctx context.Context) error {
	limited, cancel := context.WithTimeout(ctx, serviceWait)
	defer cancel()
	_, err := service.Settle(limited, serviceSettled)
	return unsettled(ctx, err)
}

// unsettled names the log when it was the wait that ran out, and not ctx.
func unsettled(ctx context.Context, err error) error {
	if ctx.Err() == nil && errors.Is(err, context.DeadlineExceeded) {
		return errServiceUnsettled
	}
	return err
}

// startService has systemd start the daemon, or joins a start it has queued, and
// answers whichever daemon then serves in place of the one at old.
func startService(ctx context.Context, old string) (workbench.Discovery, error) {
	limited, cancel := context.WithTimeout(ctx, serviceWait)
	defer cancel()
	err := unsettled(ctx, service.Start(limited))
	d := discoverProcess()
	if d.GRPC == "" {
		// systemctl fails as soon as one start does, with a retry a second away.
		_, _ = service.Settle(limited, serviceSettled)
		d = discoverProcess()
	}
	if d.GRPC != "" && d.Socket != old {
		return d, nil
	}
	state, _ := service.Query(ctx)
	return workbench.Discovery{}, serviceFailure(state, err)
}

func serviceFailure(state service.State, err error) error {
	reason := state.Reason()
	if reason == "" && err != nil {
		reason = err.Error()
	}
	if reason == "" {
		reason = serviceNoReason
	}
	return fmt.Errorf("%w: %s; %s", errServiceDown, reason, serviceLogHint)
}

// endService has systemd see out a daemon that has closed its sockets. Until it
// does, systemctl start does nothing, and a daemon that crashed on its way out is
// brought back too soon for a look to be sure of catching it.
func endService(ctx context.Context) error {
	limited, cancel := context.WithTimeout(ctx, serviceWait)
	defer cancel()
	state, err := service.Query(limited)
	if errors.Is(err, service.ErrNoManager) || err == nil && state.Owner != service.OwnerQrouton && !state.Masked {
		return nil
	}
	err = service.Stop(limited)
	if state, queried := service.Query(limited); queried == nil && !state.Running() && !state.Moving() {
		// A unit whose file has gone cannot be stopped, or need to be.
		return nil
	}
	return unsettled(ctx, err)
}

// serviceServes reports whether the service would run bin as this launch means
// to, or says what stands in the way. A service nobody has set up says nothing.
func serviceServes(state service.State, bin string) (serves bool, note string) {
	home, _ := os.UserHomeDir()
	switch {
	case !state.Manager:
		return false, ""
	case state.Masked:
		return false, serviceMaskedNote
	case state.Linked:
		return false, serviceLinkedNote
	case state.Owner == service.OwnerForeign:
		return false, serviceForeignNote
	case state.Owner == service.OwnerNone:
		return false, ""
	case !state.Enabled:
		return false, serviceOffNote
	case state.Binary != bin:
		return false, fmt.Sprintf(serviceOtherBinaryFormat, state.Binary)
	case config.RootOverridden() || config.OrgsOverridden() ||
		!state.Runs(bin, os.Getenv(configHomeEnvVar), os.Getenv(cacheHomeEnvVar), home):
		return false, serviceOtherFoldersNote
	}
	return true, ""
}

// startDetached starts every daemon that systemd does not run. A failure of the
// service's is no longer news once one does. It returns errOvertaken if systemd's
// published first, and the one started here then never took the ticket in spec.
func startDetached(ctx context.Context, bin string, spec launch.WorkbenchSpec, env []string) error {
	err := launch.Detach(ctx, launch.WorkbenchArgv(bin, spec), env, spec.Socket, workbenchLog(spec))
	var exited *exec.ExitError
	switch {
	case err == nil:
		service.ClearFailure(ctx)
	case errors.As(err, &exited) && exited.ExitCode() == service.ExitServing:
		_ = os.Remove(workbenchLog(spec))
		return errOvertaken
	}
	return err
}

// daemonLog is where the daemon at socket logs. systemd keeps a managed one's.
func daemonLog(socket string) string {
	if d := discoverProcess(); d.Managed && d.Socket == socket {
		return service.JournalCommand
	}
	return workbench.ProcessLog(socket)
}

// reachable is daemonWindows for a launcher that may be of another build, and
// says how to be rid of a managed daemon no window of this build can speak to.
func reachable(d workbench.Discovery) (uint32, error) {
	windows, err := daemonWindows(d.GRPC)
	var incompatible *incompatibleError
	if d.Managed && errors.As(err, &incompatible) {
		return windows, fmt.Errorf("%w; %s", err, serviceIncompatibleHint)
	}
	return windows, err
}
