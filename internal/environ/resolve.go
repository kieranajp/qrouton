package environ

import (
	"context"
	"errors"
	"time"
)

// ErrStopped is a wait for an environment that a daemon on its way out ended.
var ErrStopped = errors.New("the environment is no longer being looked up")

// retryPause keeps a shell that fails from holding up one lookup after another.
var retryPause = time.Minute

// Resolver finds the environment that nobody's launch has supplied. With an
// error it answers the best it could do without one.
type Resolver func(context.Context) ([]string, error)

// source is a Resolver and how far it has got. mu guards it all.
type source struct {
	resolve Resolver
	ctx     context.Context
	// answered is closed once held is fit to use, however it came about.
	answered chan struct{}
	// superseded says a launch has supplied an environment, which outranks this.
	superseded bool
	// failed says held is only the best the Resolver could do.
	failed  bool
	retryAt time.Time
	running *attempt
}

type attempt struct {
	done   chan struct{}
	cancel context.CancelFunc
}

// need is what brings a caller to wait.
type need int

const (
	// firstAnswer waits only while there has been no answer at all, so that a
	// lookup made under a lock is not held up by a retry.
	firstAnswer need = iota
	// workingAnswer also retries a Resolver that has failed.
	workingAnswer
	// newAnswer replaces an answer the Resolver has given.
	newAnswer
)

// Install has resolve supply the environment, once something needs it, until a
// launch does. Nothing waits for it any longer once ctx ends.
func Install(ctx context.Context, resolve Resolver) {
	mu.Lock()
	defer mu.Unlock()
	from.supersede()
	from = &source{ctx: ctx, resolve: resolve, answered: make(chan struct{})}
}

// Await waits as a lookup does, for callers about to set a time limit on one.
func Await(ctx context.Context) error { return await(ctx, firstAnswer) }

// Settle waits for the environment, trying again if the last try failed over a
// minute ago. Call it before setting a time limit or taking a lock that starting an
// agent needs. It answers no error for a failure, which leaves an environment that may still do.
func Settle(ctx context.Context) error { return await(ctx, workingAnswer) }

// Settled reports whether Settle would return at once.
func Settled() bool {
	mu.Lock()
	defer mu.Unlock()
	return from == nil || from.superseded || from.ctx.Err() != nil || !from.wants(workingAnswer)
}

// Refresh is Settle that looks up afresh an environment no launch supplied, and
// keeps the last one if that fails.
func Refresh(ctx context.Context) error { return await(ctx, newAnswer) }

// Answered is closed once lookups no longer have to wait.
func Answered() <-chan struct{} {
	mu.Lock()
	defer mu.Unlock()
	if from != nil {
		return from.answered
	}
	closed := make(chan struct{})
	close(closed)
	return closed
}

func await(ctx context.Context, n need) error {
	mu.Lock()
	s := from
	if s == nil || s.superseded {
		mu.Unlock()
		return nil
	}
	if s.ctx.Err() != nil {
		mu.Unlock()
		return ErrStopped
	}
	if !s.wants(n) {
		mu.Unlock()
		return nil
	}
	a := s.attempt()
	mu.Unlock()
	select {
	case <-a.done:
	case <-s.ctx.Done():
	case <-ctx.Done():
		return ctx.Err()
	}
	mu.Lock()
	defer mu.Unlock()
	if !s.superseded && s.ctx.Err() != nil {
		return ErrStopped
	}
	return nil
}

func (s *source) known() bool {
	select {
	case <-s.answered:
		return true
	default:
		return false
	}
}

func (s *source) wants(n need) bool {
	switch {
	case !s.known():
		return true
	case n == firstAnswer, time.Now().Before(s.retryAt):
		return false
	}
	return s.failed || n == newAnswer
}

// attempt starts the only attempt there may be at a time, or joins it.
func (s *source) attempt() *attempt {
	if s.running != nil {
		return s.running
	}
	ctx, cancel := context.WithCancel(s.ctx)
	a := &attempt{done: make(chan struct{}), cancel: cancel}
	s.running = a
	go func() {
		env, err := s.resolve(ctx)
		mu.Lock()
		defer mu.Unlock()
		if s.running != a {
			return
		}
		if ctx.Err() == nil {
			s.take(env, err)
		}
		s.end()
	}()
	return a
}

func (s *source) take(env []string, err error) {
	first := !s.known()
	s.retryAt = time.Time{}
	if err != nil {
		s.retryAt = time.Now().Add(retryPause)
	}
	if err == nil || first || s.failed {
		held, s.failed = env, err != nil
	}
	if first {
		close(s.answered)
	}
}

func (s *source) end() {
	if s.running != nil {
		s.running.cancel()
		close(s.running.done)
		s.running = nil
	}
}

func (s *source) supersede() {
	if s == nil {
		return
	}
	s.superseded = true
	if !s.known() {
		close(s.answered)
	}
	s.end()
}
