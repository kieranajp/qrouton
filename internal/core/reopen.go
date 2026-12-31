package core

import (
	"context"
	"fmt"
	"log"
	"slices"
	"sync"
)

// reopening is the sessions that the daemon before this one stopped.
type reopening struct {
	mu sync.Mutex
	// active lasts until every session has been tried.
	active  bool
	waiting []string
	failed  []string
}

func (r *reopening) holds(slug string) bool {
	r.mu.Lock()
	defer r.mu.Unlock()
	return slices.Contains(r.waiting, slug)
}

func (r *reopening) release(slug string) {
	r.mu.Lock()
	defer r.mu.Unlock()
	r.waiting = slices.DeleteFunc(r.waiting, func(held string) bool { return held == slug })
}

func (r *reopening) fail(slug string, err error) {
	log.Printf(reopenFailedLogFormat, slug, err)
	r.mu.Lock()
	defer r.mu.Unlock()
	r.failed = append(r.failed, fmt.Sprintf(reopenFailedFormat, slug, err))
}

// Reopen starts the named sessions, unseen, once gone says that the daemon that
// ran them has ended. It returns at once. Until a session has had its one try,
// nothing else may start it, and this core counts as starting work.
func (c *Core) Reopen(slugs []string, gone func(context.Context) error) error {
	held := &c.Sessions.reopening
	held.mu.Lock()
	held.active, held.waiting = true, slices.Clone(slugs)
	held.mu.Unlock()
	return c.Assembly.starts.Go(func() {
		defer func() {
			held.mu.Lock()
			held.active = false
			held.mu.Unlock()
		}()
		err := gone(c.Assembly.startCtx)
		if err == nil {
			err = settled()
		}
		for _, slug := range slugs {
			if c.Assembly.startCtx.Err() != nil {
				return
			}
			c.Sessions.reopen(slug, err, c.Term.startHidden)
		}
	})
}

// Reopened reports whether any session has yet to be tried, and names each that
// could not, with why.
func (c *Core) Reopened() (waiting bool, failed []string) {
	held := &c.Sessions.reopening
	held.mu.Lock()
	defer held.mu.Unlock()
	return held.active, slices.Clone(held.failed)
}

func (s *Sessions) reopen(slug string, err error, run func(*SessionState) error) {
	s.showMu.Lock()
	defer s.showMu.Unlock()
	s.reopening.release(slug)
	if err == nil {
		if root := s.boot.root(slug); root == "" {
			err = UnknownSession(slug)
		} else {
			err = s.bootHidden(root, "", "", true, run)
		}
	}
	if err != nil {
		s.reopening.fail(slug, err)
	}
}
