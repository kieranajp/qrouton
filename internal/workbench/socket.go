package workbench

import (
	"bufio"
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"os"
	"os/user"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"syscall"
	"testing"
	"time"

	"github.com/kieranajp/qrouton/internal/atomicfile"
	"github.com/kieranajp/qrouton/internal/randomid"
	"github.com/kieranajp/qrouton/internal/vault"
)

// Discovery is the one process endpoint external launchers may use. Legacy is
// true when a live socket exists without a published endpoint.
type Discovery struct {
	GRPC   string
	Socket string
	Legacy bool
	// Managed says that systemd runs the daemon.
	Managed bool
}

type processDescriptor struct {
	Version int    `json:"version"`
	Socket  string `json:"socket"`
	PID     int    `json:"pid"`
	Managed bool   `json:"managed,omitempty"`
	// HandingOver lets a managed daemon publish over this one. It counts only
	// while the socket answers, so it lapses with the daemon that wrote it.
	HandingOver bool `json:"handing_over,omitempty"`
}

func (d processDescriptor) names(other processDescriptor) bool {
	return d.Socket == other.Socket && d.PID == other.PID
}

// Request is one call on the control socket.
type AssetFocusRequest struct {
	Index int `json:"index"`
}

type Request struct {
	BugReport        *BugReportRequest          `json:"bug_report,omitempty"`
	AssetFocus       *AssetFocusRequest         `json:"asset_focus,omitempty"`
	Op               string                     `json:"op"`
	ID               string                     `json:"id,omitempty"`
	Full             bool                       `json:"full,omitempty"`
	Root             string                     `json:"root,omitempty"`
	Activity         string                     `json:"activity,omitempty"`
	Generation       uint64                     `json:"generation,omitempty"`
	Options          *WindowOptions             `json:"options,omitempty"`
	Picker           *PickerRequest             `json:"picker,omitempty"`
	Ticket           *TicketRequest             `json:"ticket,omitempty"`
	Launch           *LaunchRequest             `json:"launch,omitempty"`
	Stop             *StopRequest               `json:"stop,omitempty"`
	Restart          *RestartRequest            `json:"restart,omitempty"`
	RunnerGeneration *RunnerGenerationRequest   `json:"runner_generation,omitempty"`
	Lifecycle        *DelegatedLifecycleRequest `json:"lifecycle,omitempty"`
	AgentEvent       *AgentEventRequest         `json:"agent_event,omitempty"`
	VaultSearch      *vault.Query               `json:"vault_search,omitempty"`
	VaultRead        *vault.ReadRequest         `json:"vault_read,omitempty"`
}

// Response is the desktop process's single-line answer.
type Response struct {
	BugReport      *BugReport        `json:"bug_report,omitempty"`
	AssetSelection *AssetSelection   `json:"asset_selection,omitempty"`
	ID             string            `json:"id,omitempty"`
	Text           string            `json:"text,omitempty"`
	Terminal       *TerminalState    `json:"terminal,omitempty"`
	Exists         bool              `json:"exists,omitempty"`
	IDs            []string          `json:"ids,omitempty"`
	Viewport       *DocumentViewport `json:"viewport,omitempty"`
	VaultResult    *vault.Result     `json:"vault_result,omitempty"`
	VaultExcerpt   *vault.Excerpt    `json:"vault_excerpt,omitempty"`
	Outcome        string            `json:"outcome,omitempty"`
	Launch         *LaunchAnswer     `json:"launch,omitempty"`
	Stop           *StopAnswer       `json:"stop,omitempty"`
	Restart        *RestartAnswer    `json:"restart,omitempty"`
	Status         *StatusAnswer     `json:"status,omitempty"`
	Error          string            `json:"error,omitempty"`
	// Then runs once the answer has been sent.
	Then func() `json:"-"`
}

// LaunchRequest is a new launch presenting itself to the running daemon. Env
// holds credentials, so neither end may log it.
type LaunchRequest struct {
	Build string `json:"build"`
	// Protocol is the gRPC protocol the launcher's build speaks.
	Protocol    uint32   `json:"protocol"`
	Bin         string   `json:"bin"`
	Env         []string `json:"env"`
	Interactive bool     `json:"interactive,omitempty"`
	// Ticket says the launch opens no window if one is already up.
	Ticket bool `json:"ticket,omitempty"`
	// Waits says the launcher can wait for a daemon that systemd restarts.
	Waits bool `json:"waits,omitempty"`
	// Move asks a daemon that systemd does not run to give way to the service.
	Move bool `json:"move,omitempty"`
}

// LaunchAnswer is what the daemon made of a launch. Notes are for the user.
// Replaced means a successor now holds the process endpoint, unless Managed says
// that systemd has yet to start it. The launcher then waits, and presents itself
// again. Windows counts those open at the time that can follow the daemon.
type LaunchAnswer struct {
	Notes    []string `json:"notes,omitempty"`
	Replaced bool     `json:"replaced,omitempty"`
	Managed  bool     `json:"managed,omitempty"`
	Runner   string   `json:"runner,omitempty"`
	Windows  uint32   `json:"windows,omitempty"`
}

// StopRequest asks the daemon to go. Force ends whatever is running.
type StopRequest struct {
	Force bool `json:"force,omitempty"`
}

// StopAnswer is sent before the daemon goes, unless Refused says why it stays.
// Windows counts those open, which have been told.
type StopAnswer struct {
	Refused string `json:"refused,omitempty"`
	Windows uint32 `json:"windows,omitempty"`
}

// RestartRequest asks the daemon to give way to the installed build. Force ends
// whatever is running, whose sessions the new daemon reopens.
type RestartRequest struct {
	Force bool `json:"force,omitempty"`
}

// RestartAnswer is sent before any agent stops. Result is one of the Restart
// values, Reason says why nothing was restarted, and Build is the installed one.
type RestartAnswer struct {
	Result string `json:"result"`
	Reason string `json:"reason,omitempty"`
	Build  string `json:"build,omitempty"`
}

// StatusAnswer describes the daemon as it stands. Working means an agent, a tab
// process or a session start is running.
type StatusAnswer struct {
	Build   string `json:"build"`
	Windows uint32 `json:"windows"`
	Working bool   `json:"working"`
	// Program is the qrouton this daemon runs from, with no symlink in its path.
	Program string `json:"program,omitempty"`
	// Installed is the build on disk when it is not the one running, and Problem
	// is why it cannot start.
	Installed string `json:"installed,omitempty"`
	Problem   string `json:"problem,omitempty"`
	// Reopening says that sessions from before a restart have yet to reopen, and
	// Unopened names those that could not, with why.
	Reopening bool     `json:"reopening,omitempty"`
	Unopened  []string `json:"unopened,omitempty"`
}

// TicketRequest is the canonical ticket URL and the user-level request the
// external tool generated for it.
type TicketRequest struct {
	URL    string `json:"url"`
	Prompt string `json:"prompt,omitempty"`
}

type RunnerGenerationRequest struct {
	Provider   string `json:"provider"`
	Generation uint64 `json:"generation"`
}

type DelegatedLifecycleRequest struct {
	Provider   string    `json:"provider"`
	Generation uint64    `json:"generation"`
	Kind       string    `json:"kind"`
	ID         string    `json:"id"`
	Type       string    `json:"type,omitempty"`
	TaskName   string    `json:"task_name,omitempty"`
	ParentID   string    `json:"parent_id,omitempty"`
	Timestamp  time.Time `json:"timestamp"`
}

// AgentEventRequest is one runner hook, reduced by the hook binary to what the
// agent tree needs. Model text arrives truncated and is shown, never read.
type AgentEventRequest struct {
	Provider   string    `json:"provider"`
	Generation uint64    `json:"generation"`
	Hook       string    `json:"hook"`
	Timestamp  time.Time `json:"timestamp"`
	// AgentID is the agent the hook fired in, and empty for the root.
	AgentID   string `json:"agent_id,omitempty"`
	AgentType string `json:"agent_type,omitempty"`
	// ConversationID and TranscriptPath name the root's conversation, and are empty on a subagent's hook.
	ConversationID string `json:"conversation_id,omitempty"`
	TranscriptPath string `json:"transcript_path,omitempty"`

	ToolUseID string `json:"tool_use_id,omitempty"`
	Tool      string `json:"tool,omitempty"`
	Target    string `json:"target,omitempty"`

	Spawn   *AgentSpawn   `json:"spawn,omitempty"`
	ChildID string        `json:"child_id,omitempty"`
	Outcome *AgentOutcome `json:"outcome,omitempty"`

	Message          string `json:"message,omitempty"`
	NotificationType string `json:"notification_type,omitempty"`
	// Interrupt is a tool failure the user caused by interrupting the turn.
	Interrupt bool `json:"interrupt,omitempty"`
	// PullRequestCreated is a Bash call that ran gh pr create and succeeded.
	PullRequestCreated bool `json:"pull_request_created,omitempty"`

	// FullyIdle means no subagent is running, whatever was last heard of one.
	FullyIdle bool `json:"fully_idle,omitempty"`
	// Killed are subagents the caller ended, which report nothing themselves.
	Killed []string `json:"killed,omitempty"`

	BackgroundTasks []string           `json:"background_tasks,omitempty"`
	Notifications   []TaskNotification `json:"notifications,omitempty"`
}

// AgentSpawn is the Agent tool's input: what the caller asked for.
type AgentSpawn struct {
	Type        string `json:"type,omitempty"`
	Description string `json:"description,omitempty"`
	Async       bool   `json:"async,omitempty"`
}

// AgentOutcome is how a spawned agent finished, as the harness reports it.
type AgentOutcome struct {
	Status     string `json:"status"`
	Tokens     int    `json:"tokens,omitempty"`
	DurationMs int64  `json:"duration_ms,omitempty"`
	ToolUses   int    `json:"tool_uses,omitempty"`
}

// TaskNotification is a background agent's result, delivered to its caller as
// a prompt.
type TaskNotification struct {
	TaskID    string       `json:"task_id"`
	ToolUseID string       `json:"tool_use_id,omitempty"`
	Result    string       `json:"result,omitempty"`
	Outcome   AgentOutcome `json:"outcome"`
}

// NewSocketPath reserves an address for a desktop process's control socket.
// macOS caps a unix socket path at 104 bytes, so it is keyed on a token under a
// per-uid directory rather than on the session — which also makes the handle
// valid before onboarding has chosen a session.
func NewSocketPath() (string, error) {
	dir, err := SocketDirectory()
	if err != nil {
		return "", err
	}
	return filepath.Join(dir, randomid.Hex(socketTokenBytes)+socketSuffix), nil
}

// socketRoot is not /tmp/qrouton: that is where a scratch build of the
// binary conventionally lands, and a file there would block every mkdir.
const userSocketRoot = "/tmp/qrouton-sock"

var socketRoot = userSocketRoot

// SetSocketRootForTest moves every socket, descriptor and launch lock under
// root, and answers where they were.
func SetSocketRootForTest(root string) (previous string) {
	if !testing.Testing() {
		panic("the socket root is fixed outside tests")
	}
	previous, socketRoot = socketRoot, root
	return previous
}

func socketDir() string {
	if testing.Testing() && socketRoot == userSocketRoot {
		panic("this test would reach the user's own sockets; run its package through testenv")
	}
	return filepath.Join(socketRoot, strconv.Itoa(os.Getuid()))
}

// ValidateSocketDirectory checks both levels before a launcher opens lock files.
func ValidateSocketDirectory() error {
	dir := socketDir()
	for _, path := range []string{filepath.Dir(dir), dir} {
		info, err := os.Lstat(path)
		if err != nil {
			return err
		}
		if !info.IsDir() || info.Sys().(*syscall.Stat_t).Uid != uint32(os.Getuid()) || info.Mode().Perm()&0o077 != 0 {
			return fmt.Errorf("%w: %s", ErrUnsafeSocket, path)
		}
	}
	return nil
}

func (d Discovery) ValidateSockets() error {
	if filepath.Clean(d.Socket) != d.Socket || filepath.Dir(d.Socket) != socketDir() || !strings.HasSuffix(d.Socket, socketSuffix) || d.GRPC != GRPCPath(d.Socket) {
		return ErrInvalidProcessDescriptor
	}
	for _, path := range []string{d.Socket, d.GRPC} {
		info, err := os.Lstat(path)
		if err != nil {
			return err
		}
		if info.Mode()&os.ModeSocket == 0 || info.Sys().(*syscall.Stat_t).Uid != uint32(os.Getuid()) {
			return fmt.Errorf("%w: %s", ErrUnsafeSocket, path)
		}
	}
	return nil
}

// SocketDirectory makes this user's socket directory if it is absent, and
// refuses one another user could have put anything in.
func SocketDirectory() (string, error) {
	dir := socketDir()
	for _, level := range []string{filepath.Dir(dir), dir} {
		if err := privateDirectory(level); err != nil {
			return "", err
		}
	}
	return dir, nil
}

// CheckSocketDirectory applies the rule of SocketDirectory and changes nothing.
// A directory that is absent passes.
func CheckSocketDirectory() error {
	dir := socketDir()
	for _, level := range []string{filepath.Dir(dir), dir} {
		if _, err := trustedDirectory(level); err != nil {
			if errors.Is(err, os.ErrNotExist) {
				return nil
			}
			return err
		}
	}
	return nil
}

var directoryOwner = func(info os.FileInfo) int { return int(info.Sys().(*syscall.Stat_t).Uid) }

func accountName(uid int) string {
	id := strconv.Itoa(uid)
	if account, err := user.LookupId(id); err == nil {
		return account.Username
	}
	return "uid " + id
}

// writableDirectory never has a daemon's sockets removed. In the root, only this
// user's own level is ever read, so closing it is enough, but another account's
// daemon may be below it.
func writableDirectory(path string, mode os.FileMode) error {
	refused := &SocketDirectoryError{Path: path, Problem: fmt.Sprintf(directoryWritableFormat, mode), Fix: fmt.Sprintf(closeFormat, path)}
	if path == socketDir() {
		refused.Fix = fmt.Sprintf(takeBackFormat, path, os.Getuid())
		return refused
	}
	var others []string
	entries, _ := os.ReadDir(path)
	for _, entry := range entries {
		if info, err := entry.Info(); err == nil && directoryOwner(info) != os.Getuid() {
			others = append(others, accountName(directoryOwner(info)))
		}
	}
	if len(others) > 0 {
		names := strings.Join(others, ", ")
		refused.Problem += fmt.Sprintf(othersInsideFormat, names)
		refused.Fix = fmt.Sprintf(othersStopFormat, names, path)
	}
	return refused
}

func privateDirectory(path string) error {
	if err := os.Mkdir(path, socketDirMode); err != nil && !errors.Is(err, os.ErrExist) {
		return err
	}
	mode, err := trustedDirectory(path)
	if err != nil || mode == socketDirMode {
		return err
	}
	return os.Chmod(path, socketDirMode)
}

func trustedDirectory(path string) (os.FileMode, error) {
	info, err := os.Lstat(path)
	if err != nil {
		return 0, err
	}
	owner, mode := directoryOwner(info), info.Mode().Perm()
	switch {
	case owner != os.Getuid() && path == socketDir():
		// The level above is ours alone by now, so its owner cannot reach it.
		return mode, &SocketDirectoryError{Path: path, Problem: directoryNotOurs, Fix: fmt.Sprintf(moveAsideFormat, path)}
	case owner != os.Getuid():
		// Its owner's daemon may be serving from it, which only they can tell.
		name := accountName(owner)
		return mode, &SocketDirectoryError{Path: path, Problem: fmt.Sprintf(directoryOwnedFormat, name), Fix: fmt.Sprintf(ownerRemovesFormat, name, path)}
	case info.Mode()&os.ModeSymlink != 0:
		return mode, &SocketDirectoryError{Path: path, Problem: directoryIsSymlink, Fix: "rm " + path}
	case !info.IsDir():
		return mode, &SocketDirectoryError{Path: path, Problem: directoryIsFile, Fix: fmt.Sprintf(moveAsideFormat, path)}
	case mode&othersWrite != 0:
		return mode, writableDirectory(path, mode)
	}
	return mode, nil
}

// GRPCPath keeps the daemon beside its control socket, out of the legacy .sock scan.
func GRPCPath(socket string) string {
	return strings.TrimSuffix(socket, socketSuffix) + ".grpc"
}

// Answered reports whether something is listening on socket.
func Answered(socket string) bool {
	conn, err := net.Dial(socketNetwork, socket)
	if err != nil {
		return false
	}
	_ = conn.Close()
	return true
}

// Published reports whether socket is the live process endpoint named by the
// active descriptor.
func Published(socket string) bool {
	dir, err := SocketDirectory()
	return err == nil && published(dir, socket)
}

func published(dir, socket string) bool {
	descriptor, _, ok := readDescriptor(dir)
	return ok && descriptor.Socket == socket && validDescriptor(dir, descriptor) && Answered(socket)
}

// Discover returns the published process endpoint, or reports a live workbench
// from before endpoint publication was introduced. It finds nothing in a
// directory qrouton does not trust.
func Discover() Discovery {
	dir, err := SocketDirectory()
	if err != nil {
		return Discovery{}
	}
	return discover(dir)
}

// Look is Discover for a caller that must change nothing: it takes no lock and
// leaves stale files where they are.
func Look() (Discovery, error) {
	if err := CheckSocketDirectory(); err != nil {
		return Discovery{}, err
	}
	dir := socketDir()
	if descriptor, _, ok := readDescriptor(dir); ok && validDescriptor(dir, descriptor) && Answered(descriptor.Socket) {
		if rpc := GRPCPath(descriptor.Socket); Answered(rpc) {
			return Discovery{Socket: descriptor.Socket, GRPC: rpc, Managed: descriptor.Managed}, nil
		}
		return Discovery{Legacy: true}, nil
	}
	sockets, _ := filepath.Glob(filepath.Join(dir, "*"+socketSuffix))
	return Discovery{Legacy: slices.ContainsFunc(sockets, Answered)}, nil
}

func discover(dir string) Discovery {
	var active processDescriptor
	_ = withFileLock(dir, descriptorLockName, func() error {
		descriptor, _, ok := readDescriptor(dir)
		if !ok {
			return nil
		}
		if validDescriptor(dir, descriptor) && Answered(descriptor.Socket) {
			active = descriptor
			return nil
		}
		err := os.Remove(filepath.Join(dir, activeName))
		if os.IsNotExist(err) {
			return nil
		}
		return err
	})
	if active.Socket != "" {
		d := Discovery{Socket: active.Socket, Managed: active.Managed}
		if rpc := GRPCPath(active.Socket); Answered(rpc) {
			d.GRPC = rpc
		}
		return d
	}
	entries, err := os.ReadDir(dir)
	if err != nil {
		return Discovery{}
	}
	up := false
	for _, entry := range entries {
		if !strings.HasSuffix(entry.Name(), socketSuffix) {
			continue
		}
		socket := filepath.Join(dir, entry.Name())
		if Answered(socket) || Answered(GRPCPath(socket)) {
			up = true
			continue
		}
		// An address is reserved without creating a file, so a socket file that
		// does not answer belonged to a process that is gone.
		_ = os.Remove(socket)
		_ = os.Remove(GRPCPath(socket))
	}
	return Discovery{Legacy: up}
}

// Publish is Claim for a daemon with nothing to do first.
func Publish(socket string) error { return Claim(socket, nil) }

// Claim makes socket the only process endpoint external launchers may use, or
// returns ErrDaemonServing if a daemon that systemd runs is live. first is work
// for the daemon that serves. It holds the lock that Discover waits for.
func Claim(socket string, first func() error) error {
	return withDescriptor(socket, func(dir string, own processDescriptor) error { return claim(dir, own, first) })
}

// ClaimManaged is Claim for a daemon that systemd runs. It gives way to any live
// daemon that has not said it is handing over, since a start at login takes no
// launch lock.
func ClaimManaged(socket string, first func() error) error {
	return withDescriptor(socket, func(dir string, own processDescriptor) error {
		own.Managed = true
		return claim(dir, own, first)
	})
}

// claim runs with the descriptor lock held, so that no daemon can publish
// between its look at the others and its own descriptor.
func claim(dir string, own processDescriptor, first func() error) error {
	if other, live := liveOther(dir, own); live && (other.Managed || own.Managed && !other.HandingOver) {
		return ErrDaemonServing
	}
	if first != nil {
		if err := first(); err != nil {
			return err
		}
	}
	return announce(dir, own)
}

// PublishManaged is Publish for a daemon that systemd runs.
func PublishManaged(socket string) error { return ClaimManaged(socket, nil) }

// BeginHandingOver lets a managed daemon publish over the one at socket. It
// fails unless that is the daemon published.
func BeginHandingOver(socket string) error {
	return withDescriptor(socket, func(dir string, own processDescriptor) error {
		found, _, ok := readDescriptor(dir)
		if !ok || !found.names(own) {
			return ErrWorkbenchUnreachable
		}
		found.HandingOver = true
		return writeDescriptor(dir, found)
	})
}

// EndHandingOver answers the socket of the live daemon that took over from the
// one at socket. With none it answers nothing and publishes socket again, unmarked.
func EndHandingOver(socket string) (successor string, err error) {
	err = withDescriptor(socket, func(dir string, own processDescriptor) error {
		if other, live := liveOther(dir, own); live {
			successor = other.Socket
			return nil
		}
		return writeDescriptor(dir, own)
	})
	return successor, err
}

// withDescriptor runs fn under the descriptor lock with this process's own
// descriptor for socket.
func withDescriptor(socket string, fn func(dir string, own processDescriptor) error) error {
	dir, err := SocketDirectory()
	if err != nil {
		return err
	}
	own := processDescriptor{Version: descriptorVersion, Socket: socket, PID: os.Getpid()}
	return withDescriptorLock(dir, own, func() error { return fn(dir, own) })
}

func withDescriptorLock(dir string, own processDescriptor, fn func() error) error {
	if !validDescriptor(dir, own) {
		return ErrInvalidProcessDescriptor
	}
	return withFileLock(dir, descriptorLockName, fn)
}

// liveOther is the published daemon, if it answers and is not own.
func liveOther(dir string, own processDescriptor) (processDescriptor, bool) {
	found, _, ok := readDescriptor(dir)
	return found, ok && found.Socket != own.Socket && validDescriptor(dir, found) && Answered(found.Socket)
}

func announce(dir string, descriptor processDescriptor) error {
	if err := os.Remove(filepath.Join(dir, stoppedName)); err != nil && !os.IsNotExist(err) {
		return err
	}
	return writeDescriptor(dir, descriptor)
}

// MarkStopped records that the user stopped the daemon, until another
// publishes. A window that never heard so learns it here before starting one.
func MarkStopped() error {
	dir, err := SocketDirectory()
	if err != nil {
		return err
	}
	return os.WriteFile(filepath.Join(dir, stoppedName), nil, descriptorMode)
}

// MarkStoppedBy is MarkStopped for the daemon at socket, which leaves no mark
// beside another that is live.
func MarkStoppedBy(socket string) error {
	return withDescriptor(socket, func(dir string, own processDescriptor) error {
		if _, live := liveOther(dir, own); live {
			return nil
		}
		return MarkStopped()
	})
}

func MarkedStopped() bool {
	dir, err := SocketDirectory()
	if err != nil {
		return false
	}
	_, err = os.Lstat(filepath.Join(dir, stoppedName))
	return err == nil
}

func writeDescriptor(dir string, descriptor processDescriptor) error {
	body, err := json.Marshal(descriptor)
	if err != nil {
		return err
	}
	return atomicfile.Replace(filepath.Join(dir, activeName), body, descriptorMode)
}

// Restore publishes socket again when its descriptor has gone, as a cleaner of
// old temporary files leaves it. A descriptor naming another live process stays.
func Restore(socket string) error { return restore(socket, false) }

// RestoreManaged is Restore for a daemon that systemd runs.
func RestoreManaged(socket string) error { return restore(socket, true) }

func restore(socket string, managed bool) error {
	return withDescriptor(socket, func(dir string, own processDescriptor) error {
		if found, _, ok := readDescriptor(dir); ok && validDescriptor(dir, found) && Answered(found.Socket) {
			return nil
		}
		own.Managed = managed
		return writeDescriptor(dir, own)
	})
}

// Unpublish removes this process's descriptor only while it still names socket.
func Unpublish(socket string) {
	dir, err := SocketDirectory()
	if err != nil {
		return
	}
	unpublish(dir, processDescriptor{Version: descriptorVersion, Socket: socket, PID: os.Getpid()})
}

func unpublish(dir string, expected processDescriptor) {
	_ = withFileLock(dir, descriptorLockName, func() error {
		descriptor, _, ok := readDescriptor(dir)
		if !ok || !descriptor.names(expected) {
			return nil
		}
		err := os.Remove(filepath.Join(dir, activeName))
		if os.IsNotExist(err) {
			return nil
		}
		return err
	})
}

func readDescriptor(dir string) (processDescriptor, []byte, bool) {
	body, err := os.ReadFile(filepath.Join(dir, activeName))
	if err != nil {
		return processDescriptor{}, nil, false
	}
	var descriptor processDescriptor
	if err := json.Unmarshal(body, &descriptor); err != nil {
		return processDescriptor{}, body, true
	}
	return descriptor, body, true
}

func validDescriptor(dir string, descriptor processDescriptor) bool {
	return descriptor.Version == descriptorVersion && descriptor.PID > 0 &&
		filepath.IsAbs(descriptor.Socket) && filepath.Dir(filepath.Clean(descriptor.Socket)) == filepath.Clean(dir) &&
		strings.HasSuffix(descriptor.Socket, socketSuffix)
}

// WithLaunchLock serializes workbench discovery and launch across processes.
func WithLaunchLock(fn func() error) error {
	dir, err := SocketDirectory()
	if err != nil {
		return err
	}
	return withLaunchLock(dir, fn)
}

// WithLaunchLockContext is WithLaunchLock for a caller that may be closed
// while it waits its turn.
func WithLaunchLockContext(ctx context.Context, fn func() error) error {
	dir, err := SocketDirectory()
	if err != nil {
		return err
	}
	return atomicfile.WithLockContext(ctx, filepath.Join(dir, launchLockName), descriptorMode, fn)
}

func withLaunchLock(dir string, fn func() error) error {
	return withFileLock(dir, launchLockName, fn)
}

func withFileLock(dir, name string, fn func() error) error {
	return atomicfile.WithLock(filepath.Join(dir, name), descriptorMode, fn)
}

// ProcessLog is where a workbench process's stdio lands before it belongs to a
// session, keyed on the same process token as its socket. A session that has
// been chosen owns its own log inside it.
func ProcessLog(socket string) string {
	return strings.TrimSuffix(socket, socketSuffix) + logSuffix
}

// LinkFiles belong to the one process that holds this user's ssh link to a host.
// None is a .sock, which a launch would take for an old daemon's.
type LinkFiles struct {
	// Data reaches the host's daemon, Status is for whoever holds the link, and
	// Control is ssh's own.
	Data, Status, Control string
	Log                   string
	lock                  string
}

// NewLinkFiles names the files for host. Builds whose status messages have
// different formats never share them.
func NewLinkFiles(format int, host string) (LinkFiles, error) {
	dir, err := SocketDirectory()
	if err != nil {
		return LinkFiles{}, err
	}
	key := sha256.Sum256([]byte(host))
	base := filepath.Join(dir, fmt.Sprintf(linkNameFormat, format, key[:linkKeyBytes]))
	return LinkFiles{Data: base + ".grpc", Status: base + ".link", Control: base + ".ctl", Log: base + logSuffix, lock: base + ".lock"}, nil
}

// WithLock covers finding, starting and ending a link.
func (f LinkFiles) WithLock(ctx context.Context, fn func() error) error {
	return atomicfile.WithLockContext(ctx, f.lock, descriptorMode, fn)
}

// Clear removes the sockets of a link that has gone. It needs the lock.
func (f LinkFiles) Clear() {
	_ = os.Remove(f.Data)
	_ = os.Remove(f.Status)
}

// Remove leaves the log, and Control while an ssh may still be using it. It
// needs the lock, whose own file goes last because that lets the next holder in.
func (f LinkFiles) Remove() {
	f.Clear()
	_ = os.Remove(f.lock)
}

// WindowLog names a log for one window of the process behind socket, which
// outlives the window and is never shared with another.
func WindowLog(socket string) string {
	return strings.TrimSuffix(socket, socketSuffix) + "." + randomid.Hex(socketTokenBytes) + windowLogSuffix
}

// Attention carries what the runner's own hooks said about its state. No tool
// exposes it, so nothing reads model output to work it out.
func (h Handle) Attention(ctx context.Context, activity string, generation uint64) error {
	_, err := h.client().call(ctx, Request{Op: OpAttention, Activity: activity, Generation: generation})
	return err
}

func (h Handle) RunnerGeneration(ctx context.Context, provider string, generation uint64) error {
	_, err := h.client().call(ctx, Request{Op: OpRunnerGeneration,
		RunnerGeneration: &RunnerGenerationRequest{Provider: provider, Generation: generation}})
	return err
}

func (h Handle) AgentEvent(ctx context.Context, event AgentEventRequest) error {
	_, err := h.client().call(ctx, Request{Op: OpAgentEvent, AgentEvent: &event})
	return err
}

func (h Handle) DelegatedLifecycle(ctx context.Context, event DelegatedLifecycleRequest) error {
	_, err := h.client().call(ctx, Request{Op: OpDelegatedLifecycle, Lifecycle: &event})
	return err
}

// OpenTicket offers one canonical ticket and its generated prompt to the
// published process endpoint.
func OpenTicket(ctx context.Context, socket, url, prompt string) (string, error) {
	res, err := (&client{socket: socket}).call(ctx, Request{
		Op: OpOpenTicket, Ticket: &TicketRequest{URL: url, Prompt: prompt},
	})
	return res.Outcome, err
}

// Launch presents a new launch to the daemon behind socket.
func Launch(ctx context.Context, socket string, req LaunchRequest) (LaunchAnswer, error) {
	res, err := (&client{socket: socket}).call(ctx, Request{Op: OpLaunch, Launch: &req})
	if err != nil {
		return LaunchAnswer{}, err
	}
	if res.Launch == nil {
		return LaunchAnswer{}, ErrNoLaunchAnswer
	}
	return *res.Launch, nil
}

// Stop asks the daemon behind socket to go.
func Stop(ctx context.Context, socket string, force bool) (StopAnswer, error) {
	res, err := (&client{socket: socket}).call(ctx, Request{Op: OpStop, Stop: &StopRequest{Force: force}})
	if err != nil {
		return StopAnswer{}, err
	}
	if res.Stop == nil {
		return StopAnswer{}, ErrNoStopAnswer
	}
	return *res.Stop, nil
}

// Restart asks the daemon behind socket to give way to the installed build. An
// older one refuses.
func Restart(ctx context.Context, socket string, force bool) (RestartAnswer, error) {
	res, err := (&client{socket: socket}).call(ctx, Request{Op: OpRestart, Restart: &RestartRequest{Force: force}})
	if err != nil {
		return RestartAnswer{}, err
	}
	if res.Restart == nil {
		return RestartAnswer{}, ErrNoRestartAnswer
	}
	return *res.Restart, nil
}

// Status asks the daemon behind socket how it stands. An older one refuses.
func Status(ctx context.Context, socket string) (StatusAnswer, error) {
	res, err := (&client{socket: socket}).call(ctx, Request{Op: OpStatus})
	if err != nil {
		return StatusAnswer{}, err
	}
	if res.Status == nil {
		return StatusAnswer{}, ErrNoStatusAnswer
	}
	return *res.Status, nil
}

type client struct {
	socket string
}

func newClient(socket string) WindowHost { return &client{socket: socket} }

func (h Handle) client() *client { return &client{socket: h.Socket} }

func (c *client) Open(ctx context.Context, opts WindowOptions) (string, error) {
	res, err := c.call(ctx, Request{Op: OpOpen, Options: &opts})
	if err != nil {
		return "", err
	}
	if res.ID == "" {
		return "", ErrWindowIDUnavailable
	}
	return res.ID, nil
}

func (c *client) Close(ctx context.Context, id string) error {
	_, err := c.call(ctx, Request{Op: OpClose, ID: id})
	return err
}

func (c *client) Read(ctx context.Context, id string, full bool) (WindowRead, error) {
	res, err := c.call(ctx, Request{Op: OpRead, ID: id, Full: full})
	if err != nil {
		return WindowRead{}, err
	}
	return WindowRead{Text: res.Text, Terminal: res.Terminal}, nil
}

func (c *client) Viewport(ctx context.Context, id string) (*DocumentViewport, error) {
	res, err := c.call(ctx, Request{Op: OpViewport, ID: id})
	return res.Viewport.Measured(), err
}

func (c *client) Exists(ctx context.Context, id string) (bool, error) {
	res, err := c.call(ctx, Request{Op: OpExists, ID: id})
	if err != nil {
		return false, err
	}
	return res.Exists, nil
}

func (c *client) List(ctx context.Context) ([]string, error) {
	res, err := c.call(ctx, Request{Op: OpList})
	if err != nil {
		return nil, err
	}
	return res.IDs, nil
}

func (c *client) Picker(ctx context.Context, req PickerRequest) error {
	_, err := c.call(ctx, Request{Op: OpPicker, Root: req.SessionRoot, Picker: &req})
	return err
}

// call sends one request and reads its answer. The connection is the framing.
func (c *client) call(ctx context.Context, req Request) (Response, error) {
	var dialer net.Dialer
	conn, err := dialer.DialContext(ctx, socketNetwork, c.socket)
	if err != nil {
		return Response{}, fmt.Errorf("%w: %w", ErrWorkbenchUnreachable, err)
	}
	defer conn.Close()
	stop := context.AfterFunc(ctx, func() { _ = conn.Close() })
	defer stop()
	if deadline, ok := ctx.Deadline(); ok {
		_ = conn.SetDeadline(deadline)
	} else {
		_ = conn.SetDeadline(time.Now().Add(CallTimeout))
	}
	line, err := json.Marshal(req)
	if err != nil {
		return Response{}, err
	}
	if _, err := conn.Write(append(line, '\n')); err != nil {
		return Response{}, fmt.Errorf("%w: %w", ErrWorkbenchUnreachable, err)
	}
	answer, err := bufio.NewReader(conn).ReadBytes('\n')
	if err != nil {
		return Response{}, fmt.Errorf("%w: %w", ErrWorkbenchUnreachable, err)
	}
	var res Response
	if err := json.Unmarshal(answer, &res); err != nil {
		return Response{}, err
	}
	if res.Error != "" {
		switch req.Op {
		case OpQueueBugReport, OpBugReportStatus, OpCancelBugReport:
			return Response{}, fmt.Errorf("%w: %s", ErrWorkbenchRefused, res.Error)
		default:
			return Response{}, errors.New(res.Error)
		}
	}
	return res, nil
}

func (c *client) FocusAsset(ctx context.Context, id string, index int) (AssetSelection, error) {
	res, err := c.call(ctx, Request{Op: OpFocusAsset, ID: id, AssetFocus: &AssetFocusRequest{Index: index}})
	if err != nil {
		return AssetSelection{}, err
	}
	selection := res.AssetSelection
	if selection == nil || selection.CurrentIndex < 1 || selection.CurrentIndex > selection.Count || selection.Revision == 0 {
		return AssetSelection{}, ErrAssetSelectionUnavailable
	}
	return *selection, nil
}
