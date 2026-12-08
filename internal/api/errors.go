package api

import (
	"errors"
	"fmt"

	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/session"
	"google.golang.org/genproto/googleapis/rpc/errdetails"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

var (
	ErrNoClient         = errors.New("this call carries no client id from Hello")
	ErrSubscriberBehind = errors.New("this subscriber fell too far behind the event stream; subscribe again")
	ErrNoSize           = errors.New("a resize names no size")
	ErrNoSubscriber     = errors.New("this client has no live event stream to replay to; subscribe first")
	ErrAssetChanged     = errors.New("the asset changed on disk since it was first read")
	ErrBrowserServing   = errors.New("the browser endpoint is already serving or waiting for its port, or this server has closed")
	ErrTrailingData     = errors.New("the body holds more than one JSON value")
	ErrTagNotUTF8       = errors.New("tag must be valid UTF-8 with no unpaired surrogate escape")
	ErrTagNotString     = errors.New("tag must be a string")
)

// errorDomain names qrouton as the owner of every ErrorInfo reason below.
const errorDomain = "qrouton"

// NoSubscriber reports an attach whose replay reached no live stream of its client.
func NoSubscriber(err error) bool { return errors.Is(FromStatus(err), ErrNoSubscriber) }

func protocolMismatch(client, core uint32) error {
	return fmt.Errorf("the client speaks protocol %d and the core speaks %d", client, core)
}

// wireErrors is the one table between sentinels and status codes. Each
// sentinel crosses the wire as an ErrorInfo reason, so the text stays the
// page's and identity never depends on it. A joined error takes the code of
// its first row and carries every row's reason.
var wireErrors = []struct {
	sentinel error
	code     codes.Code
	reason   string
}{
	{core.ErrUnavailable, codes.Unimplemented, "UNAVAILABLE"},
	{core.ErrNotFound, codes.NotFound, "NOT_FOUND"},
	{core.ErrNoConversation, codes.FailedPrecondition, "NO_CONVERSATION"},
	{core.ErrProfileUnswitchable, codes.FailedPrecondition, "PROFILE_UNSWITCHABLE"},
	{core.ErrGroupNotDrained, codes.Aborted, "GROUP_NOT_DRAINED"},
	{core.ErrNoEditorCommand, codes.FailedPrecondition, "NO_EDITOR_COMMAND"},
	{core.ErrNoViewport, codes.FailedPrecondition, "NO_VIEWPORT"},
	{core.ErrDocumentChanged, codes.Aborted, "DOCUMENT_CHANGED"},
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
	{core.ErrAssetIndex, codes.OutOfRange, "ASSET_INDEX"},
	{core.ErrInvalidStart, codes.InvalidArgument, "INVALID_REQUEST"},
	{core.ErrUnknownRepository, codes.InvalidArgument, "UNKNOWN_REPOSITORY"},
	{core.ErrSessionExists, codes.FailedPrecondition, "SESSION_EXISTS"},
	{session.ErrBranchExists, codes.FailedPrecondition, "BRANCH_EXISTS"},
	{launch.ErrNoRunnerInstalled, codes.FailedPrecondition, "NO_RUNNER"},
	{core.ErrStartBusy, codes.ResourceExhausted, "START_BUSY"},
	{core.ErrShuttingDown, codes.Unavailable, "SHUTTING_DOWN"},
	{ErrNoSubscriber, codes.FailedPrecondition, "NO_SUBSCRIBER"},
	{ErrAssetChanged, codes.Aborted, "ASSET_CHANGED"},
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
