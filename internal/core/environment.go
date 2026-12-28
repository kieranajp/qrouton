package core

import (
	"context"
	"errors"

	"github.com/kieranajp/qrouton/internal/environ"
)

// settled waits for the environment that agents start in. Call it before taking
// a lock that a stop or a launch of qrouton also needs.
func settled() error { return environmentReady(environ.Settle(context.Background())) }

// environmentReady reads a wait that the end of this core cut short as the
// refusal any other call would get by then.
func environmentReady(err error) error {
	if errors.Is(err, environ.ErrStopped) {
		return ErrShuttingDown
	}
	return err
}
