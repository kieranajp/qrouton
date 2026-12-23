package api

import (
	"context"
	"crypto/subtle"
	"encoding/json"
	"encoding/json/jsontext"
	"errors"
	"fmt"
	"io"
	"log"
	"mime"
	"net"
	"net/http"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/hostos"
	"github.com/kieranajp/qrouton/internal/session"
	"google.golang.org/genproto/googleapis/rpc/errdetails"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/status"
)

// browserCore is every core call the browser endpoint makes.
type browserCore interface {
	Start(context.Context, core.StartRequest) (core.StartResult, error)
	ListStarted(core.StartedScope) ([]core.StartedSession, error)
	GetStarted(string, core.StartedScope) (core.StartedSession, error)
}

// ServeBrowser serves the session start endpoint on loopback at port, reading
// the allowed origins from cfg on every request. A port another process holds,
// as the workbench a relaunch replaces does until it exits, is retried in the
// background until it frees or Close stops it; every other failure returns.
func (p *InProcess) ServeBrowser(cfg *config.Config, port int) error {
	token, err := config.BrowserToken()
	if err != nil {
		return err
	}
	handler := func(listener net.Listener) http.Handler {
		return &browserHandler{cfg: cfg, token: []byte(token), port: listener.Addr().(*net.TCPAddr).Port, core: p.core.Assembly}
	}
	address := net.JoinHostPort(browserHost, strconv.Itoa(port))
	listener, err := net.Listen("tcp", address)
	if hostos.AddressInUse(err) {
		return p.awaitBrowserPort(address, handler, err)
	}
	if err != nil {
		return err
	}
	return p.serveBrowser(listener, handler(listener))
}

// awaitBrowserPort retries address until it binds, then serves it. It logs the
// taken port and the bind once each, not every attempt.
func (p *InProcess) awaitBrowserPort(address string, handler func(net.Listener) http.Handler, taken error) error {
	ctx, cancel := context.WithCancel(context.Background())
	done := make(chan struct{})
	p.mu.Lock()
	if p.closed || p.browser != nil || p.browserRetry != nil {
		p.mu.Unlock()
		cancel()
		return ErrBrowserServing
	}
	p.browserRetry, p.browserRetried = cancel, done
	p.mu.Unlock()
	log.Printf(browserTakenLogFormat, taken)
	go func() {
		defer close(done)
		defer cancel()
		listener, err := retryListen(ctx, address)
		if err != nil {
			if ctx.Err() == nil {
				log.Printf(browserNotServingLogFormat, err)
			}
			return
		}
		// A Close that came first has marked the server closed, so this
		// closes the listener rather than serving it.
		if err := p.serveBrowser(listener, handler(listener)); err != nil {
			return
		}
		log.Printf(browserServingLogFormat, listener.Addr())
	}()
	return nil
}

// retryListen binds address, backing off from browserRetryFirst to
// browserRetryCap while it is taken, until it binds, fails another way or ctx ends.
func retryListen(ctx context.Context, address string) (net.Listener, error) {
	delay := browserRetryFirst
	timer := time.NewTimer(delay)
	defer timer.Stop()
	for {
		select {
		case <-ctx.Done():
			return nil, ctx.Err()
		case <-timer.C:
		}
		listener, err := net.Listen("tcp", address)
		if !hostos.AddressInUse(err) {
			return listener, err
		}
		delay = min(2*delay, browserRetryCap)
		timer.Reset(delay)
	}
}

// browserAddress is where the endpoint listens, or nil when it does not.
func (p *InProcess) browserAddress() net.Addr {
	p.mu.Lock()
	defer p.mu.Unlock()
	return p.browserAddr
}

func (p *InProcess) serveBrowser(listener net.Listener, handler http.Handler) error {
	server := &http.Server{Handler: handler, ReadHeaderTimeout: browserHeaderTimeout,
		ReadTimeout: browserReadTimeout, IdleTimeout: browserIdleTimeout}
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.closed || p.browser != nil {
		_ = listener.Close()
		return ErrBrowserServing
	}
	done := make(chan struct{})
	p.browser, p.browserAddr, p.browserDone = server, listener.Addr(), done
	go func() {
		defer close(done)
		_ = server.Serve(listener)
	}()
	return nil
}

// closeBrowser stops any retry for a taken port, then stops accepting and
// waits out the grace for every request in flight, so a cancelled start
// answers its 503, then drops what is left.
func (p *InProcess) closeBrowser() {
	p.mu.Lock()
	p.closed = true
	stopRetry, retried := p.browserRetry, p.browserRetried
	p.mu.Unlock()
	if stopRetry != nil {
		stopRetry()
		<-retried
	}
	// A retry that bound before closed was set is serving now; read it after.
	p.mu.Lock()
	server, done := p.browser, p.browserDone
	p.mu.Unlock()
	if server == nil {
		return
	}
	ctx, cancel := context.WithTimeout(context.Background(), p.browserGrace)
	defer cancel()
	if err := server.Shutdown(ctx); err != nil {
		_ = server.Close()
	}
	<-done
}

type browserHandler struct {
	cfg   *config.Config
	token []byte
	port  int
	core  browserCore
}

// browserStart is the request body. Its keys are the only ones accepted.
type browserStart struct {
	Repo    string          `json:"repo"`
	Path    string          `json:"path"`
	Commit  string          `json:"commit"`
	Prompt  string          `json:"prompt"`
	Context json.RawMessage `json:"context"`
	Branch  string          `json:"branch"`
	Tag     json.RawMessage `json:"tag"`
	Name    string          `json:"name"`
}

type browserStarted struct {
	Session string `json:"session"`
	Name    string `json:"name"`
	Branch  string `json:"branch"`
}

type browserSessions struct {
	Sessions []core.StartedSession `json:"sessions"`
}

type browserError struct {
	Error browserRefusal `json:"error"`
}

type browserRefusal struct {
	Reason  string `json:"reason"`
	Message string `json:"message"`
}

// ServeHTTP runs every check in a fixed order: Host, then Origin, then the
// token, then the route and the request itself. Each refusal stops at the first
// check it fails. No answer may be stored: each is live state behind a token
// header no cache keys on, and each depends on the Origin.
func (h *browserHandler) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	w.Header().Set(headerCacheControl, cacheNoStore)
	w.Header().Set(headerVary, headerOrigin)
	if r.Host != net.JoinHostPort(browserLocalhost, strconv.Itoa(h.port)) && r.Host != net.JoinHostPort(browserHost, strconv.Itoa(h.port)) {
		refuse(w, http.StatusForbidden, reasonForbiddenHost, msgForbiddenHost)
		return
	}
	var scope core.StartedScope
	origin := ""
	if origins := r.Header.Values(headerOrigin); len(origins) > 0 {
		if len(origins) != 1 || !h.allowed(origins[0]) {
			refuse(w, http.StatusForbidden, reasonForbiddenOrigin, msgForbiddenOrigin)
			return
		}
		origin, scope = origins[0], core.StartedScope{Origin: origins[0]}
		w.Header().Set(headerAllowOrigin, origin)
		if r.Method == http.MethodOptions {
			w.Header().Set(headerAllowMethods, preflightMethods)
			w.Header().Set(headerAllowHeaders, allowedRequestHeaders)
			w.WriteHeader(http.StatusNoContent)
			return
		}
	}
	tokens := r.Header.Values(headerToken)
	if len(h.token) == 0 || len(tokens) != 1 || subtle.ConstantTimeCompare([]byte(tokens[0]), h.token) != 1 {
		refuse(w, http.StatusUnauthorized, reasonUnauthenticated, msgUnauthenticated)
		return
	}
	switch {
	case r.URL.Path == browserStartPath:
		if method(w, r, http.MethodPost, startAllow, msgMethodNotAllowed) {
			h.start(w, r, origin)
		}
	case r.URL.Path == browserListPath:
		if method(w, r, http.MethodGet, readAllow, msgReadMethodNotAllowed) {
			started, err := h.core.ListStarted(scope)
			if err != nil {
				refuseWith(w, err)
				return
			}
			answer(w, http.StatusOK, browserSessions{Sessions: started})
		}
	case strings.HasPrefix(r.URL.Path, browserGetPrefix):
		if method(w, r, http.MethodGet, readAllow, msgReadMethodNotAllowed) {
			started, err := h.core.GetStarted(strings.TrimPrefix(r.URL.Path, browserGetPrefix), scope)
			if err != nil {
				refuseWith(w, err)
				return
			}
			answer(w, http.StatusOK, started)
		}
	default:
		refuse(w, http.StatusNotFound, reasonNotFound, msgNotFound)
	}
}

// method answers an OPTIONS or a wrong method with the route's own Allow, and
// reports whether the request is the route's method.
func method(w http.ResponseWriter, r *http.Request, want, allow, refusal string) bool {
	if r.Method == want {
		return true
	}
	w.Header().Set(headerAllow, allow)
	if r.Method == http.MethodOptions {
		w.WriteHeader(http.StatusNoContent)
		return false
	}
	refuse(w, http.StatusMethodNotAllowed, reasonMethodNotAllowed, refusal)
	return false
}

func (h *browserHandler) start(w http.ResponseWriter, r *http.Request, origin string) {
	if media, _, err := mime.ParseMediaType(r.Header.Get(headerContentType)); err != nil || media != mediaJSON {
		refuse(w, http.StatusUnsupportedMediaType, reasonUnsupportedMediaType, msgUnsupportedMediaType)
		return
	}
	if r.ContentLength > browserBodyLimit {
		refuse(w, http.StatusRequestEntityTooLarge, reasonBodyTooLarge, msgBodyTooLarge)
		return
	}
	req, err := decodeBrowserStart(http.MaxBytesReader(w, r.Body, browserBodyLimit))
	if err != nil {
		var tooLarge *http.MaxBytesError
		if errors.As(err, &tooLarge) {
			refuse(w, http.StatusRequestEntityTooLarge, reasonBodyTooLarge, msgBodyTooLarge)
			return
		}
		refuseWith(w, fmt.Errorf("%w: %w", core.ErrInvalidStart, err))
		return
	}
	req.Via, req.Origin = session.StartViaBrowser, origin
	started, err := h.core.Start(r.Context(), req)
	if err != nil {
		refuseWith(w, err)
		return
	}
	answer(w, http.StatusCreated, browserStarted{Session: started.Slug, Name: started.Name, Branch: started.Branch})
}

func (h *browserHandler) allowed(origin string) bool {
	if origin == originNull {
		return false
	}
	return slices.Contains(h.cfg.Snapshot().BrowserStart.Origins, origin)
}

func decodeBrowserStart(body io.Reader) (core.StartRequest, error) {
	decoder := json.NewDecoder(body)
	decoder.DisallowUnknownFields()
	var in browserStart
	if err := decoder.Decode(&in); err != nil {
		return core.StartRequest{}, err
	}
	if _, err := decoder.Token(); !errors.Is(err, io.EOF) {
		if err == nil {
			err = ErrTrailingData
		}
		return core.StartRequest{}, err
	}
	tag, err := decodeBrowserTag(in.Tag)
	if err != nil {
		return core.StartRequest{}, err
	}
	return core.StartRequest{Repo: in.Repo, Path: in.Path, Commit: in.Commit, Prompt: in.Prompt, Context: in.Context, Branch: in.Branch, Name: in.Name, Tag: tag}, nil
}

// decodeBrowserTag reads the raw value because encoding/json would turn invalid
// UTF-8 or an unpaired surrogate escape into U+FFFD, and the tag must reach the
// core as sent. jsontext holds a string to RFC 7493, which refuses both.
func decodeBrowserTag(raw json.RawMessage) (string, error) {
	if len(raw) == 0 {
		return "", nil
	}
	var tag string
	if err := json.Unmarshal(raw, &tag); err != nil {
		return "", ErrTagNotString
	}
	if !jsontext.Value(raw).IsValid() {
		return "", ErrTagNotUTF8
	}
	return tag, nil
}

// statusOf is the code, the first reason and the text err reaches a gRPC client with.
func statusOf(err error) (codes.Code, string, string) {
	s := status.Convert(ToStatus(err))
	for _, detail := range s.Details() {
		if info, ok := detail.(*errdetails.ErrorInfo); ok && info.GetDomain() == errorDomain {
			return s.Code(), info.GetReason(), s.Message()
		}
	}
	return s.Code(), reasonUnknown, s.Message()
}

func httpStatus(code codes.Code) int {
	switch code {
	case codes.InvalidArgument:
		return http.StatusBadRequest
	case codes.FailedPrecondition:
		return http.StatusConflict
	case codes.ResourceExhausted:
		return http.StatusTooManyRequests
	case codes.Unavailable:
		return http.StatusServiceUnavailable
	case codes.NotFound:
		return http.StatusNotFound
	}
	return http.StatusInternalServerError
}

func refuseWith(w http.ResponseWriter, err error) {
	code, reason, message := statusOf(err)
	refuse(w, httpStatus(code), reason, message)
}

func refuse(w http.ResponseWriter, code int, reason, message string) {
	answer(w, code, browserError{Error: browserRefusal{Reason: reason, Message: message}})
}

func answer(w http.ResponseWriter, code int, body any) {
	w.Header().Set(headerContentType, mediaJSON)
	w.WriteHeader(code)
	_ = json.NewEncoder(w).Encode(body)
}
