package diagram

import "errors"

// Sentinel errors a failed diagram carries.
var (
	// A foreignObject is how d2 draws a |md| block: arbitrary HTML.
	ErrEmbeddedMarkup = errors.New(embeddedMarkupError)
	ErrRemoteImage    = errors.New(remoteImageError)
	ErrMalformedSVG   = errors.New(malformedError)
	ErrTimedOut       = errors.New(timedOutError)
	ErrPanicked       = errors.New(panickedError)
	ErrNoRuler        = errors.New(noRulerError)
)
