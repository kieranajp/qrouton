package remote

import (
	"errors"
	"fmt"
)

var (
	// ErrRefused marks a sign-in the host turned down. Repeating one can get an
	// address blocked.
	ErrRefused = errors.New("ssh refused the sign-in")
	// ErrHostKey is a refusal by this end, which did not trust the host.
	ErrHostKey = fmt.Errorf("%w over the host key", ErrRefused)
	ErrNoHost  = errors.New("name a host, as ssh would take it")

	ErrOrphan   = errors.New("an ssh that an earlier qrouton started will not end; it shares its connection at")
	ErrNoDaemon = errors.New("the host has no daemon running")
	ErrNotFound = errors.New("the host has no qrouton on its login path")
	ErrTooOld   = errors.New("the host's qrouton has no relay")
)

// Failure is why an ssh that ran has ended. Its words are ssh's, unless Own
// says that they are qrouton's.
type Failure struct {
	Text  string
	Own   bool
	cause error
}

func (f *Failure) Error() string { return f.Text }

func (f *Failure) Unwrap() error { return f.cause }
