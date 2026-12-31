package main

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log"
	"path/filepath"
	"strings"
	"time"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/urfave/cli/v2"
)

const (
	// goneWait outlasts the slowest stop of the daemon that a restart replaces.
	goneWait = 30 * time.Second
	// restartWait outlasts the check of the installed build and its start.
	restartWait = 40 * time.Second
	// reopenWait outlasts goneWait, after which every session is tried at once.
	reopenWait = goneWait + 10*time.Second
)

// restartReport is what possess restart prints as JSON. Other programs read it, so
// a field may be added but never renamed.
type restartReport struct {
	workbench.RestartAnswer
	// Program is the qrouton that the daemon now runs from, which may not be this one.
	Program string `json:"program,omitempty"`
	// Unopened names each session that did not reopen, with why.
	Unopened []string `json:"unopened,omitempty"`
	// Unconfirmed says that the new daemon never said whether they all did.
	Unconfirmed bool `json:"unconfirmed,omitempty"`
}

func possessRestart(c *cli.Context) error {
	if arg := c.Args().First(); arg != "" {
		return fmt.Errorf(unknownPossessFormat, errUnknownCommand, arg)
	}
	var report restartReport
	var next, log string
	err := workbench.WithLaunchLockContext(c.Context, func() (err error) {
		report.RestartAnswer, err = askRestart(c.Context, c.Bool(forceFlag))
		if report.Result == workbench.RestartDone || report.Result == workbench.RestartNothing {
			next = discoverProcess().Socket
			log = daemonLog(next)
		}
		return err
	})
	if err != nil {
		return err
	}
	if next != "" {
		// Without the lock, which a window looking for the new daemon needs. A restart
		// that another one overtook has the same sessions to wait for.
		status, known := awaitReopened(c.Context, next)
		report.Program, report.Unopened, report.Unconfirmed = status.Program, status.Unopened, !known
	}
	if c.Bool(jsonFlag) {
		err = json.NewEncoder(c.App.Writer).Encode(report)
	}
	switch report.Result {
	case workbench.RestartRefused:
		return errors.Join(err, errors.New(report.Reason))
	case workbench.RestartUnusable:
		return errors.Join(err, fmt.Errorf(unusableFormat, report.Reason))
	}
	if c.Bool(jsonFlag) {
		return err
	}
	if report.Result == workbench.RestartNothing {
		fmt.Fprintln(c.App.Writer, report.Reason)
		return nil
	}
	fmt.Fprintf(c.App.Writer, restartedFormat, report.Build)
	for _, session := range report.Unopened {
		fmt.Fprintf(c.App.Writer, unopenedFormat, session)
	}
	switch {
	case report.Unconfirmed:
		fmt.Fprintf(c.App.Writer, reopenUnknownFormat, log)
	case len(report.Unopened) == 0:
		fmt.Fprintln(c.App.Writer, reopenedText)
	}
	return nil
}

func askRestart(ctx context.Context, force bool) (answer workbench.RestartAnswer, err error) {
	discovery, err := awaitClosing(ctx)
	if err != nil {
		return answer, errStopLegacy
	}
	if discovery.Socket == "" {
		return workbench.RestartAnswer{Result: workbench.RestartNothing, Reason: nothingToStop}, nil
	}
	limited, cancel := context.WithTimeout(ctx, restartWait)
	defer cancel()
	answer, err = workbench.Restart(limited, discovery.Socket, force)
	if err != nil && !errors.Is(err, workbench.ErrWorkbenchUnreachable) {
		return workbench.RestartAnswer{Result: workbench.RestartRefused, Reason: errTooOldToRestart.Error()}, nil
	}
	return answer, err
}

// awaitReopened answers what the daemon at socket last said, once it has tried to
// reopen every session. It is not known whether they all did if that daemon goes first.
func awaitReopened(ctx context.Context, socket string) (last workbench.StatusAnswer, known bool) {
	ctx, cancel := context.WithTimeout(ctx, reopenWait)
	defer cancel()
	for workbench.Answered(socket) {
		if status, err := workbench.Status(ctx, socket); err == nil {
			if last = status; !last.Reopening {
				return last, true
			}
		}
		select {
		case <-ctx.Done():
			return last, false
		case <-time.After(closingInterval):
		}
	}
	return last, false
}

// restart gives way to the installed build. Nothing stops until that build's
// daemon has published, and then only once the caller has its answer.
func (d *daemon) restart(req workbench.RestartRequest) (workbench.RestartAnswer, func()) {
	d.mu.Lock()
	defer d.mu.Unlock()
	answer := func(result string, reason error, build string) workbench.RestartAnswer {
		return workbench.RestartAnswer{Result: result, Reason: reason.Error(), Build: build}
	}
	if d.managed {
		return answer(workbench.RestartRefused, errRestartManaged, ""), nil
	}
	if !workbench.Published(d.ports.spec.Socket) {
		return answer(workbench.RestartNothing, errRestartedAlready, ""), nil
	}
	bin := d.installed.target()
	if marked(bin) && d.core.Updates.State().Installed == "" {
		return answer(workbench.RestartUnusable, errUnopened, ""), nil
	}
	found, err := checkBuild(context.Background(), bin)
	switch {
	case err != nil:
		return answer(workbench.RestartUnusable, err, found.Build), nil
	case found.Build == d.build:
		return answer(workbench.RestartNothing, errSameBuild, found.Build), nil
	case found.Unfinished:
		return answer(workbench.RestartUnusable, errUnfinished, found.Build), nil
	case req.Force && !found.Reopens && len(d.core.Sessions.Live()) != 0:
		return answer(workbench.RestartUnusable, errCannotReopen, found.Build), nil
	}
	if next, err := config.Load(); err == nil && next.Root != d.ports.cfg.Snapshot().Root && len(d.core.Sessions.Live()) != 0 {
		return answer(workbench.RestartRefused, errRestartRootMoves, found.Build), nil
	}
	work, busy := core.KeepWork, errRestartBusy
	if req.Force {
		work, busy = core.StopWork, errRestartStarting
	}
	err = d.core.Replace(work, func(offer func() (string, string)) error { return d.succeedWithWork(bin, offer) })
	switch {
	case errors.Is(err, core.ErrHostBusy):
		return answer(workbench.RestartRefused, busy, found.Build), nil
	case err != nil:
		return answer(workbench.RestartUnusable, err, found.Build), nil
	}
	return workbench.RestartAnswer{Result: workbench.RestartDone, Build: found.Build}, d.retire
}

// succeedWithWork leaves the successor a list of the sessions to reopen, and takes
// it back if none comes up.
func (d *daemon) succeedWithWork(bin string, offer func() (string, string)) error {
	list := workbench.ReopenList{Socket: d.ports.spec.Socket, Root: d.sessionsRoot(), Written: time.Now(),
		Sessions: d.core.Sessions.Live(), Rail: d.core.Sessions.Rail()}
	if err := workbench.SaveReopen(list); err != nil {
		return err
	}
	err := d.detachSuccessor(bin, environ.Now(), list.Socket, offer)
	if err != nil {
		return errors.Join(err, workbench.DropReopen())
	}
	return nil
}

func (d *daemon) sessionsRoot() string {
	root := d.ports.cfg.Snapshot().Root
	if real, err := filepath.EvalSymlinks(root); err == nil {
		return real
	}
	return filepath.Clean(root)
}

// reopen takes up the sessions that the daemon before this one stopped. One that a
// restart started must have that list, and its error keeps it from publishing. Any
// other takes what a failed restart left, unless it ran in another sessions folder.
func (d *daemon) reopen() error {
	list, err := workbench.ReadReopen()
	from := d.ports.spec.Reopens
	mine := list.Socket != "" && list.Root == d.sessionsRoot()
	switch {
	case from != "" && (err != nil || !mine || list.Socket != from):
		return errors.Join(errRestartUnread, err)
	case err != nil:
		log.Printf(reopenListLogFormat, err)
		return nil
	case !mine:
		return nil
	}
	// The list goes before they start, so this is the only record of a crash's victims.
	log.Printf(reopeningLogFormat, strings.Join(list.Sessions, ", "))
	d.core.Sessions.SetRail(list.Rail)
	return d.core.Reopen(list.Sessions, func(ctx context.Context) error { return takeOver(ctx, list.Socket) })
}

// takeOver waits for the daemon at socket to go. It deletes the list before any
// session starts, so that one which crashes this daemon cannot do so again.
func takeOver(ctx context.Context, socket string) error {
	var stays error
	for deadline := time.Now().Add(goneWait); workbench.Answered(socket); {
		if time.Now().After(deadline) {
			stays = errOldDaemonStays
			break
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(closingInterval):
		}
	}
	return errors.Join(stays, workbench.DropReopen())
}
