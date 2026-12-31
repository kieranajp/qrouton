package core

import (
	"errors"
	"fmt"

	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/launch"
)

var ErrUnavailable = errors.New("this client cannot do that")

// Unavailable is a sentinel with its own text that also matches ErrUnavailable,
// so a caller can test for the one refusal or for any.
func Unavailable(text string) error {
	return &unavailable{text: text}
}

type unavailable struct{ text string }

func (u *unavailable) Error() string { return u.text }

func (u *unavailable) Is(target error) bool { return target == ErrUnavailable }

var ErrNotFound = errors.New("no such thing")

// NotFound is a refusal with its own text that also matches ErrNotFound.
func NotFound(text string) error {
	return &notFound{text: text}
}

type notFound struct{ text string }

func (n *notFound) Error() string { return n.text }

func (n *notFound) Is(target error) bool { return target == ErrNotFound }

// ErrCleanupRefused means that what a clean up would lose is not what the user
// confirmed, so nothing was deleted.
var ErrCleanupRefused = errors.New("clean up was refused")

// ErrCleanupUnconfirmed means that the caller never said what its user was shown.
var ErrCleanupUnconfirmed = &cleanupRefused{"Check what would be lost first, so nothing was deleted."}

type cleanupRefused struct{ text string }

func (c *cleanupRefused) Error() string { return c.text }

func (c *cleanupRefused) Is(target error) bool { return target == ErrCleanupRefused }

var ErrTerminalNotStarted = errors.New("terminal is not started")

var ErrNoThoughtsRoot = errors.New("this session's thoughts are in no thoughts root")

var (
	ErrBugReportInvalid       = errors.New("bug report needs an id, title, body, and deadline; an id cannot change content")
	ErrBugReportBusy          = errors.New("this session already has a bug report awaiting review or creation")
	ErrBugReportStale         = errors.New("bug report is no longer available for this session")
	ErrAssetGalleryClosed     = errors.New("asset galleries are unavailable for this session")
	ErrNotAssetGallery        = errors.New("window is not an asset gallery")
	ErrAssetIndex             = errors.New("asset index is out of range")
	ErrNoAssetFocus           = errors.New("asset focus request carries no selection")
	ErrNoWindowOptions        = errors.New("open request carries no window options")
	ErrNoWindowCommand        = errors.New("a terminal window needs a command")
	ErrNotATerminal           = errors.New("window is not a terminal")
	ErrNoSessionRoot          = errors.New("picker request carries no session root")
	ErrNoSession              = errors.New("this control socket serves no session")
	ErrSessionUnloaded        = errors.New("this session has been unloaded")
	ErrNoShellCommand         = errors.New("workbench has no shell command to run")
	ErrNoDocumentName         = errors.New("open request names no document")
	ErrNoEditorCommand        = errors.New("workbench has no editor command to open a document with")
	ErrNotAnAsset             = errors.New("that file is not an asset the gallery shows")
	ErrPathOutsideSession     = errors.New("that path is not inside the session it names")
	ErrNoViewport             = errors.New("window has no source-mapped viewport")
	ErrInvalidViewport        = errors.New("invalid document viewport report")
	ErrInvalidAssetGallery    = errors.New("invalid asset gallery options")
	ErrGalleryAssetToken      = errors.New("could not create gallery asset token")
	ErrNoTicket               = errors.New("open ticket request carries no ticket URL")
	ErrNoLaunch               = errors.New("this process takes no launches")
	ErrNoStop                 = errors.New("this process cannot be asked to stop")
	ErrNoRestart              = errors.New("this process cannot be asked to restart")
	ErrNoStatus               = errors.New("this process does not report its status")
	ErrProcessIngressOnly     = errors.New("open ticket is available only on the published process socket")
	ErrNoRunnerGeneration     = errors.New("runner generation request carries no generation")
	ErrNoDelegatedLifecycle   = errors.New("delegated lifecycle request carries no event")
	ErrNoAgentEvent           = errors.New("agent event request carries no event")
	ErrOverviewWindowPinned   = errors.New("the Overview tab stays open and stays first")
	ErrOverviewWindowReserved = errors.New("only the workbench opens the Overview tab")
	ErrNoVault                = errors.New("no thoughts index is available; carry on without it")
	ErrNoVaultRequest         = errors.New("thoughts request carries no query or reference")
	ErrAnswerTooLarge         = errors.New("document exceeds the workbench size limit")
	ErrDocumentChanged        = errors.New("the document changed on disk since the pane read it")
	ErrSettingsChanged        = errors.New("Settings changed elsewhere. Reload Settings and reapply your changes.")
	ErrNotAnswerable          = errors.New("window is not a spec or an audit")
	ErrWrongSend              = errors.New("that line is not the one this document sends")
	ErrNoSuchAsset            = NotFound("no open deck or gallery serves that asset")
	ErrNoAgentCommand         = errors.New("workbench has no agent command to run")
	ErrNoConfig               = errors.New("workbench has no configuration to assemble sessions against")
	ErrAddRunning             = errors.New("this session is already adding repositories")
	ErrMissingHandoff         = errors.New("ask the outgoing agent to write a fresh handoff summary before switching to guided")
	ErrSwitching              = errors.New("This session is already switching to guided.")
	ErrAlreadyGuided          = errors.New("This session is already guided.")
	ErrSwitchAsked            = errors.New("The agent has asked to switch by itself. Close this and answer its request.")
	ErrSwitchStarted          = errors.New("The switch has already started, so it can’t be cancelled.")
	ErrPicksChanged           = errors.New("A repository is no longer available. Refresh and check your selection.")
	ErrAgentWorking           = errors.New("The agent is still working. Wait for it to finish, then try again.")
	ErrAgentDelegating        = errors.New("The agent is waiting for its helpers. Wait for them to finish, then try again.")
	ErrAgentNeedsYou          = errors.New("The agent needs you. Answer it, then try again.")
	ErrAgentStopped           = errors.New("The agent isn’t running. Reload the session, then try again.")
	ErrLineUncertain          = errors.New("The request may have been sent. Check the agent’s terminal before you try again.")
	ErrSwitchAgentStopped     = errors.New("The agent stopped or was restarted before the switch, so nothing changed.")
	ErrSwitchTimeout          = errors.New("The agent didn’t write a summary within 30 minutes, so nothing changed.")
	ErrPickerStale            = errors.New("that escalation has already been answered or has expired")
	ErrProfileUnswitchable    = errors.New("this session's runner cannot switch profile")
	ErrGroupNotDrained        = errors.New("a process the session started outlived being killed")
	ErrInvalidStart           = errors.New("the start request is invalid")
	ErrUnknownRepository      = errors.New("qrouton does not list that repository; add its owner in Settings or refresh the repository list")
	ErrSessionExists          = errors.New("a session already holds every folder name tried for this start")
	ErrStartBusy              = errors.New("too many session starts are already waiting")
	ErrReopening              = errors.New("this session is about to reopen after a restart; try again in a moment")
	ErrShuttingDown           = errors.New("qrouton is shutting down")
	ErrDraftRefused           = errors.New("the draft has a field to fix")
	ErrSettingsRefused        = errors.New("the settings have a field to fix")
	ErrProfileMissing         = errors.New("that profile is no longer configured")
	// ErrNoConversation means no hook has named the session's conversation yet,
	// which any prompt fixes.
	ErrNoConversation = errors.New(noConversationRefusal)
)

var (
	ErrNoOwners         = errors.New(noOwnersError)
	ErrUIScale          = errors.New(uiScaleRefusal)
	ErrUIScaleAction    = errors.New(unknownUIScaleAction)
	ErrStickerDuplicate = errors.New(stickerDuplicate)
	ErrOpenConfig       = errors.New("config.json could not be opened")
	ErrNoRelaunch       = errors.New("workbench has no way to relaunch itself into a new sessions root")

	ErrNoSessionShown     = errors.New("sign in opens in a session: start or open one first")
	ErrManifestUnreadable = errors.New("session manifest could not be loaded")
	ErrProfileLabel       = errors.New("a profile needs a name")
	ErrProfileTaken       = errors.New("this runner already has a profile with that name")
	ErrProfileFolder      = errors.New("a profile's folder must be an absolute path")

	ErrNoRevealCommand    = Unavailable("workbench has no command to reveal a session's directory with")
	ErrNoOpenTextCommand  = Unavailable("workbench has no command to open a file in a text editor")
	ErrNoCopyImageCommand = Unavailable("workbench has no command to copy an image to the clipboard with")
	ErrNoCopyFileCommand  = Unavailable("workbench has no command to copy a file to the clipboard with")
)

func noSuchWindow(id string) error {
	return NotFound(fmt.Sprintf("no open window with id %q", id))
}

func noSuchTerminal(id string) error {
	return NotFound(fmt.Sprintf("no conversation terminal with id %q", id))
}

func UnknownSession(slug string) error {
	return NotFound(fmt.Sprintf("no session named %q under the sessions root", slug))
}

// agentAlreadyRunning is a supervisor that outlived its workbench, which the one
// workbench at a time means cannot happen — so it is reported rather than shown.
func agentAlreadyRunning(slug string, pid int) error {
	return fmt.Errorf("session %q already has an agent running as pid %d, or programs that it left in that process group", slug, pid)
}

func unknownOperation(op string) error {
	return fmt.Errorf("unknown workbench operation %q", op)
}

// refused keeps err's text, which the user reads, and also matches sentinel.
func refused(sentinel, err error) error { return &refusal{sentinel: sentinel, err: err} }

type refusal struct{ sentinel, err error }

func (r *refusal) Error() string { return r.err.Error() }

func (r *refusal) Unwrap() []error { return []error{r.sentinel, r.err} }

// draftRefused turns a validation problem into the refusal the window
// shows, so pressing Create on an invalid form says which field.
func draftRefused(p assembly.Problem) error { return refused(ErrDraftRefused, draftProblem(p)) }

// draftProblem is a start's refusal, which keeps the status its HTTP callers know.
func draftProblem(p assembly.Problem) error {
	return fmt.Errorf("%s: %s", p.Field, p.Message)
}

// settingsRefused names the field a settings or first-run answer must fix.
func settingsRefused(field string, err error) error {
	return refused(ErrSettingsRefused, fmt.Errorf(settingsWrappedFormat, field, err))
}

func settingsRefusedText(field, text string) error {
	return refused(ErrSettingsRefused, fmt.Errorf(settingsRefusalFormat, field, text))
}

func invalidStart(field, rule string) error {
	return fmt.Errorf("%w: %s %s", ErrInvalidStart, field, rule)
}

func runnerNotInstalled(id string) error {
	return fmt.Errorf("%w: browserStart.runner names %q", launch.ErrNoRunnerInstalled, id)
}

// missingProfile is a profile the client named that config no longer holds.
func missingProfile(runner, id string) error {
	return refused(ErrProfileMissing, profileUnavailable(runner, id))
}

// profileUnavailable is a start's missing profile, which keeps the status its HTTP callers know.
func profileUnavailable(runner, id string) error {
	return fmt.Errorf(profileMissingFormat, launch.ErrProfileUnavailable, runner, id)
}

func manifestUnreadable(path string, err error) error {
	return fmt.Errorf("%w: %s: %w", ErrManifestUnreadable, path, err)
}

// ErrHostBusy keeps a daemon whose work a replacement would end.
var ErrHostBusy = errors.New("finish or unload running sessions, tabs and session starts first")
