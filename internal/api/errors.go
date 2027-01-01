package api

import (
	"errors"
	"fmt"

	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
	sessionstatus "github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/ticket"
	"google.golang.org/genproto/googleapis/rpc/errdetails"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

var (
	ErrSocketDirectory  = errors.New("the workbench socket needs an absolute path in a private directory owned by this user")
	ErrOtherDraft       = errors.New("finish the new session draft in the other window first")
	ErrNoClient         = errors.New("this call carries no client id from Hello")
	ErrStreamReplaced   = errors.New("another subscription replaced this event stream")
	ErrSubscriberBehind = errors.New("this subscriber fell too far behind the event stream; subscribe again")
	ErrInvalidLine      = errors.New("document lines start at one")
	ErrNoSize           = errors.New("a terminal needs a positive size")
	ErrTerminalBusy     = errors.New("another client drives this terminal")
	ErrNoControl        = errors.New("this client has no current grant for this terminal")
	ErrAckAhead         = errors.New("this client acknowledged terminal output it was never sent")
	ErrLifetime         = errors.New("this terminal belongs to a different lifetime")
	ErrNoSubscriber     = errors.New("this client has no live event stream to replay to; subscribe first")
	ErrAssetChanged     = errors.New("the asset changed on disk since it was first read")
	ErrBrowserServing   = errors.New("the browser endpoint is already serving or waiting for its port, or this server has closed")
	ErrTrailingData     = errors.New("the body holds more than one JSON value")
	ErrNoAnswer         = errors.New("the client did not answer in time")
	ErrNoCall           = errors.New("no call awaits this client's answer with that id")
	ErrWorkbenchStopped = errors.New("the workbench was stopped")
	// ErrNoStream is a call whose clients took no request, such as one whose stream is reconnecting.
	ErrNoStream     = core.Unavailable("no client that can do this is listening right now; try again")
	ErrTagNotUTF8   = errors.New("tag must be valid UTF-8 with no unpaired surrogate escape")
	ErrTagNotString = errors.New("tag must be a string")
)

// errorDomain names qrouton as the owner of every ErrorInfo reason below.
const errorDomain = "qrouton"

func protocolMismatch(client, core uint32) error {
	return fmt.Errorf("the client speaks protocol %d and the core speaks %d", client, core)
}

// wireErrors is the one table between sentinels and status codes. Each
// sentinel crosses the wire as an ErrorInfo reason, so the text is only
// for the user and identity never depends on it. A joined error takes the code of
// its first row and carries every row's reason.
var wireErrors = []struct {
	sentinel error
	code     codes.Code
	reason   string
}{
	{core.ErrUnavailable, codes.Unimplemented, "UNAVAILABLE"},
	{core.ErrNoRevealCommand, codes.Unimplemented, "NO_REVEAL_COMMAND"},
	{core.ErrNoOpenTextCommand, codes.Unimplemented, "NO_OPEN_TEXT_COMMAND"},
	{core.ErrNoCopyImageCommand, codes.Unimplemented, "NO_COPY_IMAGE_COMMAND"},
	{core.ErrNoCopyFileCommand, codes.Unimplemented, "NO_COPY_FILE_COMMAND"},
	{core.ErrNotFound, codes.NotFound, "NOT_FOUND"},
	{core.ErrNoConversation, codes.FailedPrecondition, "NO_CONVERSATION"},
	{core.ErrProfileUnswitchable, codes.FailedPrecondition, "PROFILE_UNSWITCHABLE"},
	{core.ErrCleanupRefused, codes.Aborted, "CLEANUP_REFUSED"},
	{core.ErrGroupNotDrained, codes.Aborted, "GROUP_NOT_DRAINED"},
	{core.ErrNoEditorCommand, codes.FailedPrecondition, "NO_EDITOR_COMMAND"},
	{core.ErrNoViewport, codes.FailedPrecondition, "NO_VIEWPORT"},
	{core.ErrAnswerTooLarge, codes.ResourceExhausted, "ANSWER_TOO_LARGE"},
	{core.ErrDocumentChanged, codes.Aborted, "DOCUMENT_CHANGED"},
	{core.ErrSettingsChanged, codes.Aborted, "SETTINGS_CHANGED"},
	{core.ErrWrongSend, codes.InvalidArgument, "WRONG_SEND"},
	{core.ErrBugReportStale, codes.FailedPrecondition, "BUG_REPORT_STALE"},
	{core.ErrNoSession, codes.FailedPrecondition, "NO_SESSION"},
	{core.ErrSessionUnloaded, codes.FailedPrecondition, "SESSION_UNLOADED"},
	{core.ErrManifestUnreadable, codes.FailedPrecondition, "MANIFEST_UNREADABLE"},
	{core.ErrNoShellCommand, codes.FailedPrecondition, "NO_SHELL_COMMAND"},
	{core.ErrNoDocumentName, codes.InvalidArgument, "NO_DOCUMENT_NAME"},
	{core.ErrPathOutsideSession, codes.InvalidArgument, "PATH_OUTSIDE_SESSION"},
	{core.ErrNotAnAsset, codes.InvalidArgument, "NOT_AN_ASSET"},
	{core.ErrOverviewWindowPinned, codes.FailedPrecondition, "OVERVIEW_WINDOW_PINNED"},
	{core.ErrInvalidViewport, codes.InvalidArgument, "INVALID_VIEWPORT"},
	{core.ErrNotAnswerable, codes.FailedPrecondition, "NOT_ANSWERABLE"},
	{core.ErrTerminalNotStarted, codes.FailedPrecondition, "TERMINAL_NOT_STARTED"},
	{core.ErrNotAssetGallery, codes.FailedPrecondition, "NOT_ASSET_GALLERY"},
	{core.ErrInvalidAssetGallery, codes.InvalidArgument, "INVALID_ASSET_GALLERY"},
	{core.ErrAssetGalleryClosed, codes.FailedPrecondition, "ASSET_GALLERY_CLOSED"},
	{sessionstatus.ErrNoSuchGallery, codes.NotFound, "NO_SUCH_GALLERY"},
	{core.ErrAssetIndex, codes.OutOfRange, "ASSET_INDEX"},
	{core.ErrInvalidStart, codes.InvalidArgument, "INVALID_REQUEST"},
	{core.ErrUnknownRepository, codes.InvalidArgument, "UNKNOWN_REPOSITORY"},
	{core.ErrSessionExists, codes.FailedPrecondition, "SESSION_EXISTS"},
	{session.ErrBranchExists, codes.FailedPrecondition, "BRANCH_EXISTS"},
	{launch.ErrLocationMissing, codes.NotFound, "LOCATION_MISSING"},
	{launch.ErrLocationAmbiguous, codes.FailedPrecondition, "LOCATION_AMBIGUOUS"},
	{launch.ErrOutsideSession, codes.InvalidArgument, "OUTSIDE_SESSION"},
	{launch.ErrNoEditor, codes.FailedPrecondition, "NO_EDITOR"},
	{launch.ErrNoRunnerInstalled, codes.FailedPrecondition, "NO_RUNNER"},
	{core.ErrStartBusy, codes.ResourceExhausted, "START_BUSY"},
	{core.ErrHostBusy, codes.FailedPrecondition, "HOST_BUSY"},
	{core.ErrReopening, codes.FailedPrecondition, "SESSION_REOPENING"},
	{core.ErrShuttingDown, codes.Unavailable, "SHUTTING_DOWN"},
	{core.ErrNoAgentCommand, codes.Internal, "NO_AGENT_COMMAND"},
	{core.ErrNoConfig, codes.Internal, "NO_CONFIG"},
	{core.ErrNoRelaunch, codes.Internal, "NO_RELAUNCH"},
	{core.ErrOpenConfig, codes.Internal, "OPEN_CONFIG"},
	{core.ErrDraftRefused, codes.InvalidArgument, "DRAFT_REFUSED"},
	{core.ErrSettingsRefused, codes.InvalidArgument, "SETTINGS_REFUSED"},
	{core.ErrUIScaleAction, codes.InvalidArgument, "UI_SCALE_ACTION"},
	{core.ErrAddRunning, codes.FailedPrecondition, "ADD_RUNNING"},
	{ErrOtherDraft, codes.FailedPrecondition, "OTHER_DRAFT"},
	{core.ErrMissingHandoff, codes.FailedPrecondition, "MISSING_HANDOFF"},
	{core.ErrPickerStale, codes.FailedPrecondition, "PICKER_STALE"},
	{core.ErrSwitching, codes.FailedPrecondition, "SWITCHING"},
	{core.ErrAlreadyGuided, codes.FailedPrecondition, "ALREADY_GUIDED"},
	{core.ErrSwitchAsked, codes.FailedPrecondition, "SWITCH_ASKED"},
	{core.ErrSwitchStarted, codes.FailedPrecondition, "SWITCH_STARTED"},
	{core.ErrPicksChanged, codes.FailedPrecondition, "PICKS_CHANGED"},
	{core.ErrAgentWorking, codes.FailedPrecondition, "AGENT_WORKING"},
	{core.ErrAgentDelegating, codes.FailedPrecondition, "AGENT_DELEGATING"},
	{core.ErrAgentNeedsYou, codes.FailedPrecondition, "AGENT_NEEDS_YOU"},
	{core.ErrAgentStopped, codes.FailedPrecondition, "AGENT_STOPPED"},
	{core.ErrLineUncertain, codes.Unknown, "LINE_UNCERTAIN"},
	{core.ErrNoSessionShown, codes.FailedPrecondition, "NO_SESSION_SHOWN"},
	{core.ErrProfileMissing, codes.FailedPrecondition, "PROFILE_MISSING"},
	{core.ErrProfileLabel, codes.InvalidArgument, "PROFILE_LABEL"},
	{core.ErrProfileTaken, codes.AlreadyExists, "PROFILE_TAKEN"},
	{core.ErrProfileFolder, codes.InvalidArgument, "PROFILE_FOLDER"},
	{ticket.ErrUnsupportedProvider, codes.InvalidArgument, "TICKET_UNSUPPORTED"},
	{ticket.ErrNotLinearIssue, codes.InvalidArgument, "TICKET_NOT_LINEAR_ISSUE"},
	{ticket.ErrNotAsanaTask, codes.InvalidArgument, "TICKET_NOT_ASANA_TASK"},
	{ticket.ErrNotGitHubIssue, codes.InvalidArgument, "TICKET_NOT_GITHUB_ISSUE"},
	{ticket.ErrNoLinearToken, codes.FailedPrecondition, "TICKET_NO_LINEAR_TOKEN"},
	{ticket.ErrNoAsanaToken, codes.FailedPrecondition, "TICKET_NO_ASANA_TOKEN"},
	{github.ErrNoToken, codes.FailedPrecondition, "GITHUB_NO_TOKEN"},
	{ticket.ErrTicketNotFound, codes.NotFound, "TICKET_NOT_FOUND"},
	{ticket.ErrTokenRejected, codes.FailedPrecondition, "TICKET_TOKEN_REJECTED"},
	{ErrNoSize, codes.InvalidArgument, "NO_SIZE"},
	{ErrTerminalBusy, codes.AlreadyExists, "TERMINAL_BUSY"},
	{ErrNoControl, codes.FailedPrecondition, "NO_CONTROL"},
	{ErrAckAhead, codes.InvalidArgument, "ACK_AHEAD"},
	{ErrLifetime, codes.FailedPrecondition, "TERMINAL_LIFETIME"},
	{ErrNoSubscriber, codes.FailedPrecondition, "NO_SUBSCRIBER"},
	{ErrInvalidLine, codes.InvalidArgument, "INVALID_LINE"},
	{ErrAssetChanged, codes.Aborted, "ASSET_CHANGED"},
	{ErrNoAnswer, codes.DeadlineExceeded, "NO_ANSWER"},
	{ErrNoCall, codes.NotFound, "NO_CALL"},
	{ErrWorkbenchStopped, codes.Unavailable, "WORKBENCH_STOPPED"},
}

// ToStatus is the status a call fails with for err, carrying the reason of
// every sentinel err matches.
func ToStatus(err error) error {
	if err == nil {
		return nil
	}
	if _, ok := status.FromError(err); ok {
		return err
	}
	code := codes.Unknown
	var reasons []*errdetails.ErrorInfo
	for _, row := range wireErrors {
		if !errors.Is(err, row.sentinel) {
			continue
		}
		if reasons == nil {
			code = row.code
		}
		reasons = append(reasons, &errdetails.ErrorInfo{Reason: row.reason, Domain: errorDomain})
	}
	s := status.New(code, err.Error())
	for _, reason := range reasons {
		if detailed, err := s.WithDetails(reason); err == nil {
			s = detailed
		}
	}
	return s.Err()
}

// FromStatus turns a call's error back into one with the text the core gave
// it, matching every sentinel whose reason it carries.
func FromStatus(err error) error {
	if err == nil {
		return nil
	}
	s, ok := status.FromError(err)
	if !ok {
		return err
	}
	var sentinels []error
	for _, detail := range s.Details() {
		info, ok := detail.(*errdetails.ErrorInfo)
		if !ok || info.GetDomain() != errorDomain {
			continue
		}
		for _, row := range wireErrors {
			if row.reason == info.GetReason() {
				sentinels = append(sentinels, row.sentinel)
			}
		}
	}
	if len(sentinels) == 0 {
		return errors.New(s.Message())
	}
	return &refusal{text: s.Message(), sentinels: sentinels}
}

// refusal is the text a core error reached the client with, joined to every
// sentinel it matched.
type refusal struct {
	text      string
	sentinels []error
}

func (r *refusal) Error() string { return r.text }

func (r *refusal) Unwrap() []error { return r.sentinels }
