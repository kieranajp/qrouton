package api

import "time"

const (
	browserHost      = "127.0.0.1"
	browserLocalhost = "localhost"
	browserStartPath = "/v1/sessions:start"
	browserListPath  = "/v1/sessions"
	browserGetPrefix = "/v1/sessions/"
	browserBodyLimit = 128 << 10

	browserHeaderTimeout = 10 * time.Second
	browserReadTimeout   = 30 * time.Second
	browserIdleTimeout   = 60 * time.Second
	browserShutdownGrace = 5 * time.Second
	// browserRetryFirst and browserRetryCap pace the retries for a taken port.
	browserRetryFirst = 100 * time.Millisecond
	browserRetryCap   = 2 * time.Second

	browserTakenLogFormat      = "browser start: port taken, retrying until it frees: %v"
	browserServingLogFormat    = "browser start: serving on %s"
	browserNotServingLogFormat = "browser start: not serving: %v"

	headerOrigin       = "Origin"
	headerToken        = "X-Qrouton-Token"
	headerContentType  = "Content-Type"
	headerAllow        = "Allow"
	headerVary         = "Vary"
	headerCacheControl = "Cache-Control"
	headerAllowOrigin  = "Access-Control-Allow-Origin"
	headerAllowMethods = "Access-Control-Allow-Methods"
	headerAllowHeaders = "Access-Control-Allow-Headers"

	startAllow            = "POST, OPTIONS"
	readAllow             = "GET, OPTIONS"
	preflightMethods      = "GET, POST"
	allowedRequestHeaders = "Content-Type, X-Qrouton-Token"
	mediaJSON             = "application/json"
	cacheNoStore          = "no-store"
	originNull            = "null"
)

// The browser endpoint's own refusals, beside the reasons the error table gives.
const (
	reasonForbiddenHost        = "FORBIDDEN_HOST"
	reasonForbiddenOrigin      = "FORBIDDEN_ORIGIN"
	reasonUnauthenticated      = "UNAUTHENTICATED"
	reasonNotFound             = "NOT_FOUND"
	reasonMethodNotAllowed     = "METHOD_NOT_ALLOWED"
	reasonUnsupportedMediaType = "UNSUPPORTED_MEDIA_TYPE"
	reasonBodyTooLarge         = "BODY_TOO_LARGE"
	reasonUnknown              = "UNKNOWN"

	msgForbiddenHost        = "the Host header must name this machine's loopback address and port"
	msgForbiddenOrigin      = "this origin is not in browserStart.origins"
	msgUnauthenticated      = "a valid X-Qrouton-Token header is required"
	msgNotFound             = "the endpoints are GET /v1/sessions, GET /v1/sessions/{slug} and POST /v1/sessions:start"
	msgMethodNotAllowed     = "only POST starts a session"
	msgReadMethodNotAllowed = "only GET reads sessions"
	msgUnsupportedMediaType = "the body must be application/json"
	msgBodyTooLarge         = "the body must be at most 128 KiB"
)
