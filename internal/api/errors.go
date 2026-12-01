package api

import (
	"errors"
	"fmt"
	"strings"

	"github.com/kieranajp/qrouton/internal/core"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

var (
	ErrNoClient         = errors.New("this call carries no client id from Hello")
	ErrSubscriberBehind = errors.New("this subscriber fell too far behind the event stream; subscribe again")
	ErrNoSize           = errors.New("a resize names no size")
	ErrNoSubscriber     = errors.New("this client has no live event stream to replay to; subscribe first")
	ErrAssetChanged     = errors.New("the asset changed on disk since it was first read")
)

// NoSubscriber reports an attach whose replay reached no live stream of its client.
func NoSubscriber(err error) bool {
	s := status.Convert(err)
	return s.Code() == codes.FailedPrecondition && s.Message() == ErrNoSubscriber.Error()
}

func protocolMismatch(client, core uint32) error {
	return fmt.Errorf("the client speaks protocol %d and the core speaks %d", client, core)
}

// wireErrors is the one table between core sentinels and status codes, read in
// both directions so a refusal still matches its sentinel after the trip. A row
// with no rebuild shares its code, so it claims only a message holding its text.
var wireErrors = []struct {
	sentinel error
	code     codes.Code
	rebuild  func(text string) error
}{
	{core.ErrUnavailable, codes.Unimplemented, core.Unavailable},
	{core.ErrNotFound, codes.NotFound, core.NotFound},
	{core.ErrNoConversation, codes.FailedPrecondition, nil},
	{core.ErrProfileUnswitchable, codes.FailedPrecondition, nil},
	{core.ErrGroupNotDrained, codes.Aborted, nil},
}

func toStatus(err error) error {
	if err == nil {
		return nil
	}
	if _, ok := status.FromError(err); ok {
		return err
	}
	for _, row := range wireErrors {
		if errors.Is(err, row.sentinel) {
			return status.Error(row.code, err.Error())
		}
	}
	return status.Error(codes.Unknown, err.Error())
}

// FromStatus turns a call's error back into one with the text the core gave it.
func FromStatus(err error) error {
	if err == nil {
		return nil
	}
	s, ok := status.FromError(err)
	if !ok {
		return err
	}
	for _, row := range wireErrors {
		switch {
		case s.Code() != row.code:
		case row.rebuild != nil:
			return row.rebuild(s.Message())
		case strings.Contains(s.Message(), row.sentinel.Error()):
			return &refusal{text: s.Message(), sentinel: row.sentinel}
		}
	}
	return errors.New(s.Message())
}

// refusal is the text a core error reached the client with, still matching its sentinel.
type refusal struct {
	text     string
	sentinel error
}

func (r *refusal) Error() string { return r.text }

func (r *refusal) Is(target error) bool { return target == r.sentinel }
