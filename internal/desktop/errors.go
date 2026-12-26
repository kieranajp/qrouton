package desktop

import "errors"

var (
	ErrNoControlSocket = errors.New("workbench has no control socket address")
	ErrStaleFrontend   = errors.New(staleFrontendError)
	ErrConnecting      = errors.New("another connection is already being made")
	ErrAssetSeek       = errors.New("an asset seek must land at or after its start")
)
