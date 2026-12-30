package link

import "errors"

var (
	ErrDown   = errors.New("no link to this host is up")
	ErrSilent = errors.New("the process that holds this host's link did not answer")
	ErrEnded  = errors.New("the process that held this host's link has ended")
	// ErrRequest says no more, since what could not be read may hold an answer.
	ErrRequest = errors.New("a request to the link could not be read")
)

// StoppedError is why there is no connection.
type StoppedError struct {
	Reason Reason
	// Text is empty when the user has already seen it.
	Text string
}

func (e *StoppedError) Error() string { return e.Text }
