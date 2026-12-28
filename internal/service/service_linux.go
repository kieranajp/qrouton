package service

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"time"

	"github.com/kieranajp/qrouton/internal/atomicfile"
)

const Supported = true

var shown = strings.Join([]string{"LoadState", "ActiveState", "SubState", "UnitFileState", "FragmentPath", "Job",
	"Result", "ExecMainCode", "ExecMainStatus", "ConditionResult", "ConditionTimestampMonotonic",
	"NeedDaemonReload", "DropInPaths", "ExecStart", "UnsetEnvironment"}, ",")

// Query asks systemd about the service and changes nothing. It returns
// ErrNoManager where there is no user manager to ask, and ErrSlow where one that
// may be running the service does not answer in time.
func Query(ctx context.Context) (State, error) {
	out, err := quickly(ctx, "show", unitName, propertyFlag+shown)
	if ctx.Err() != nil {
		return State{}, ctx.Err()
	}
	if errors.Is(err, context.DeadlineExceeded) && unitWritten() {
		return State{}, ErrSlow
	}
	if err != nil {
		return State{}, fmt.Errorf("%w (%w)", ErrNoManager, err)
	}
	found := map[string]string{}
	for line := range strings.Lines(out) {
		name, value, _ := strings.Cut(strings.TrimSpace(line), "=")
		found[name] = value
	}
	s := State{
		Manager: true,
		Active:  found["ActiveState"],
		Sub:     found["SubState"],
		Job:     found["Job"] != "" && found["Job"] != "0",
		Masked:  found["LoadState"] == "masked" || strings.HasPrefix(found["UnitFileState"], "masked"),
		Enabled: found["UnitFileState"] == "enabled" || found["UnitFileState"] == "enabled-runtime",
		Result:  found["Result"],
		Skipped: found["ConditionResult"] == "no" && found["ConditionTimestampMonotonic"] != "" && found["ConditionTimestampMonotonic"] != "0",
	}
	status, _ := strconv.Atoi(found["ExecMainStatus"])
	switch found["ExecMainCode"] {
	case "", "0":
	case "1":
		s.ExitCode = status
	default:
		s.Signal = status
	}
	if err := s.readUnit(found); err != nil {
		return State{}, err
	}
	return s, nil
}

// readUnit settles who wrote the unit's file and the unit that systemd loaded.
// systemd says nothing of a mask or link it has yet to read.
func (s *State) readUnit(shown map[string]string) error {
	own, err := unitPath()
	if err != nil {
		return err
	}
	path := shown["FragmentPath"]
	// A folder nobody can read matters only to someone who wants a unit there.
	entry, _ := entryAt(own)
	s.Masked, s.Linked = s.Masked || entry == entryMask, entry == entryLink
	if path == "" {
		return nil
	}
	s.Owner, s.Loaded = OwnerForeign, OwnerForeign
	if !s.Linked && path != own && !sameFile(path, own) {
		return nil
	}
	body, err := os.ReadFile(path)
	u, marked := parseUnit(string(body))
	// A mask hides the file, so only what systemd holds counts.
	current := err == nil && !s.Masked && shown["NeedDaemonReload"] != "yes"
	switch {
	case current && !marked:
		s.Loaded = OwnerForeign
	case runsDaemon(shown), current && runsWritten(shown, string(body)):
		s.Loaded = OwnerQrouton
	}
	switch {
	case err == nil && marked:
		s.Owner, s.Binary, s.ConfigHome, s.CacheHome = OwnerQrouton, u.binary, u.configHome, u.cacheHome
	case errors.Is(err, fs.ErrNotExist) && s.Loaded == OwnerQrouton:
		// systemd keeps a deleted unit until its next reload.
		s.Owner = OwnerQrouton
	case errors.Is(err, fs.ErrNotExist):
		s.Owner = OwnerNone
	}
	return nil
}

type entry int

const (
	entryNone entry = iota
	entryFile
	entryLink
	entryMask
)

// entryAt looks at the unit's own name, and never at what a link there leads to.
func entryAt(path string) (entry, error) {
	info, err := os.Lstat(path)
	switch {
	case errors.Is(err, fs.ErrNotExist):
		return entryNone, nil
	case err != nil:
		return entryNone, err
	case info.Mode()&os.ModeSymlink == 0:
		return entryFile, nil
	}
	if target, err := os.Readlink(path); err == nil && target == os.DevNull {
		return entryMask, nil
	}
	return entryLink, nil
}

func unitWritten() bool {
	path, err := unitPath()
	if err != nil {
		return false
	}
	_, err = os.Lstat(path)
	return err == nil
}

func sameFile(a, b string) bool {
	first, err := os.Stat(a)
	second, missing := os.Stat(b)
	return err == nil && missing == nil && os.SameFile(first, second)
}

// usable is Query for a caller about to change a unit, which must be qrouton's
// own or not there.
func usable(ctx context.Context) (State, error) {
	s, err := Query(ctx)
	switch {
	case err != nil:
		return s, err
	case s.Masked:
		return s, ErrMasked
	case s.Linked:
		return s, ErrLinked
	case s.Owner == OwnerForeign:
		return s, ErrForeign
	case s.Loaded != OwnerQrouton && s.Up():
		return s, ErrOccupied
	}
	return s, nil
}

// Enable has systemd start bin's daemon at each login, over the config and cache
// folders this process uses. It starts nothing now.
// If it fails, it leaves no unit where there was none.
func Enable(ctx context.Context, bin string) (err error) {
	if _, err := usable(ctx); err != nil {
		return err
	}
	created, err := write(unit{binary: bin, configHome: os.Getenv(configHomeEnvVar), cacheHome: os.Getenv(cacheHomeEnvVar)})
	if err != nil {
		return err
	}
	defer func() {
		if err != nil && created {
			forgo(context.WithoutCancel(ctx))
		}
	}()
	if _, err := quickly(ctx, "daemon-reload"); err != nil {
		return err
	}
	if _, err := quickly(ctx, "enable", unitName); err != nil {
		return err
	}
	if s, err := usable(ctx); err != nil {
		return err
	} else if !s.Ours() || !s.Enabled || s.Binary != bin {
		return ErrNotLoaded
	}
	return nil
}

// forgo takes back a unit that systemd would not enable.
func forgo(ctx context.Context) {
	path, err := unitPath()
	if err != nil {
		return
	}
	_, _ = quickly(ctx, "disable", unitName)
	_ = os.Remove(path)
	_, _ = quickly(ctx, "daemon-reload")
}

// write also reports whether there was no unit before.
func write(u unit) (created bool, err error) {
	body, err := u.render()
	if err != nil {
		return false, err
	}
	path, err := unitPath()
	if err != nil {
		return false, err
	}
	// systemd may not have read a unit someone has just put here.
	switch entry, err := entryAt(path); {
	case err != nil:
		return false, err
	case entry == entryMask:
		return false, ErrMasked
	case entry == entryLink:
		return false, ErrLinked
	case entry == entryNone:
		created = true
	default:
		found, err := os.ReadFile(path)
		if err != nil {
			return false, err
		}
		if string(found) == body {
			return false, nil
		}
		if _, ours := parseUnit(string(found)); !ours {
			return false, ErrForeign
		}
	}
	if err := os.MkdirAll(filepath.Dir(path), unitDirMode); err != nil {
		return false, err
	}
	return created, atomicfile.Replace(path, []byte(body), unitMode)
}

// Disable stops systemd starting the daemon at the next login. The one running
// now is left alone, and so is a unit that is not there.
func Disable(ctx context.Context) error {
	s, err := usable(ctx)
	if errors.Is(err, ErrMasked) || (err == nil || errors.Is(err, ErrOccupied)) && s.Owner == OwnerNone {
		return nil
	}
	if err != nil {
		return err
	}
	_, err = quickly(ctx, "disable", unitName)
	return err
}

// Start returns once the daemon is ready, or has failed or been skipped. It
// joins a start or restart already under way, and forgets earlier failures.
func Start(ctx context.Context) error {
	forget(ctx)
	_, err := command(ctx, "start", unitName)
	return err
}

// Restart queues a restart and returns before it begins, so that the daemon
// asking for it can still answer its caller.
func Restart(ctx context.Context) error {
	forget(ctx)
	_, err := quickly(ctx, "restart", noBlockFlag, unitName)
	return err
}

// Stop ends the daemon or cancels the restart systemd is waiting to make. It
// returns ErrForeign for a service that is up and not known to be qrouton's.
func Stop(ctx context.Context) error {
	if ours, err := stoppable(ctx); !ours {
		return err
	}
	_, err := command(ctx, "stop", unitName)
	return err
}

// stoppable goes by the unit that systemd holds, since that is what a stop ends.
func stoppable(ctx context.Context) (bool, error) {
	s, err := Settle(ctx, func(State) bool { return true })
	if err == nil && s.Loaded != OwnerQrouton && s.Up() {
		err = ErrForeign
	}
	return err == nil && s.Loaded == OwnerQrouton, err
}

// QueueStop is Stop that returns before it begins.
func QueueStop(ctx context.Context) error {
	if ours, err := stoppable(ctx); !ours {
		return err
	}
	_, err := quickly(ctx, "stop", noBlockFlag, unitName)
	return err
}

// forget resets the count of starts, which otherwise includes the ones people
// ask for. systemd refuses for a unit it has not loaded, which has no count.
func forget(ctx context.Context) { _, _ = quickly(ctx, "reset-failed", unitName) }

// ClearFailure forgets a failure once a daemon that systemd does not run has
// taken over, or the failure would later be blamed for that daemon's end.
func ClearFailure(ctx context.Context) {
	if s, err := Query(ctx); err == nil && s.Ours() && (s.Active == activeFailed || s.Cancelled()) {
		forget(ctx)
	}
}

// Environment is what the user manager would start a service with now.
func Environment(ctx context.Context) ([]string, error) {
	out, err := quickly(ctx, "show-environment", jsonFlag)
	if err != nil {
		return nil, err
	}
	var found map[string]string
	if err := json.Unmarshal([]byte(out), &found); err != nil {
		return nil, ErrEnvironment
	}
	env := make([]string, 0, len(found))
	for name, value := range found {
		env = append(env, name+"="+value)
	}
	return env, nil
}

// Settle polls until done accepts the state, and answers that state. With no
// user manager it answers the zero State at once.
func Settle(ctx context.Context, done func(State) bool) (State, error) {
	for {
		s, err := Query(ctx)
		if errors.Is(err, ErrNoManager) {
			return State{}, nil
		}
		if err != nil && !errors.Is(err, ErrSlow) || err == nil && done(s) {
			return s, err
		}
		select {
		case <-ctx.Done():
			return s, ctx.Err()
		case <-time.After(settleInterval):
		}
	}
}
