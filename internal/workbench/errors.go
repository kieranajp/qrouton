package workbench

import (
	"errors"
	"fmt"
)

var (
	ErrWorkbenchRefused          = errors.New("workbench refused the request")
	ErrBugReportUnavailable      = errors.New("workbench returned no valid bug report outcome")
	ErrAssetSelectionUnavailable = errors.New("workbench returned no valid asset selection")
	ErrHandleIncomplete          = errors.New("session handle missing socket or session root")

	// ErrWindowIDUnavailable keeps an unaddressable window out of a caller's
	// registry.
	ErrWindowIDUnavailable = errors.New("workbench returned no window id")

	ErrWorkbenchUnreachable     = errors.New("workbench control socket unreachable")
	ErrDaemonServing            = errors.New("another qrouton daemon is already serving")
	ErrUnsafeSocket             = errors.New("unsafe workbench socket or directory")
	ErrInvalidProcessDescriptor = errors.New("invalid active-workbench descriptor")
	ErrNoLaunchAnswer           = errors.New("workbench returned no answer to the launch")
	ErrNoStopAnswer             = errors.New("workbench returned no answer to the stop")
	ErrNoRestartAnswer          = errors.New("workbench returned no answer to the restart")
	ErrNoStatusAnswer           = errors.New("workbench returned no answer about its status")
	ErrVaultAnswerMissing       = errors.New("workbench returned no vault answer")

	ErrSocketDirectoryUnsafe = errors.New("qrouton cannot trust its socket directory")
)

// SocketDirectoryError names the command that puts an untrusted directory right.
type SocketDirectoryError struct {
	Path, Problem, Fix string
}

func (e *SocketDirectoryError) Error() string {
	return fmt.Sprintf(socketDirectoryErrorFormat, ErrSocketDirectoryUnsafe, e.Path, e.Problem, e.Fix)
}

func (e *SocketDirectoryError) Unwrap() error { return ErrSocketDirectoryUnsafe }
