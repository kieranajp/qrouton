package remote

import "errors"

var (
	// ErrRefused marks a sign-in the host turned down. Repeating one can get an
	// address blocked.
	ErrRefused = errors.New("ssh refused the sign-in")
	ErrNoHost  = errors.New("name a host, as ssh would take it")
)

// refusal keeps ssh's words as the whole message.
type refusal struct{ text string }

func (r refusal) Error() string { return r.text }

func (refusal) Unwrap() error { return ErrRefused }
