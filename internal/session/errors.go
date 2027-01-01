package session

import (
	"errors"
	"fmt"
)

var ErrInvalidRole = errors.New("invalid repository role")

var ErrInvalidMode = errors.New("invalid session mode")

var ErrCheckoutOutsideSrc = errors.New("repository checkout is outside the session's src directory")

// ErrLinkedCheckout means removing the checkout would delete what a link points
// at, which can be another session's worktree.
var ErrLinkedCheckout = errors.New("repository checkout is reached through a symbolic link; remove the link and clean up again")

// ErrHiddenCheckout means permissions hide whether a checkout is reached through
// a link, so removing it could delete another session's worktree.
var ErrHiddenCheckout = errors.New("repository checkout cannot be checked for links, so nothing was removed")

var ErrNoPinnedRevision = errors.New("reference repository has no pinned revision")

// ErrNoCloneURL means a manifest cannot be resumed: Create always records a
// clone URL, so one without it was hand-edited or truncated.
var ErrNoCloneURL = errors.New("repository records no clone URL")

var ErrNotHeld = errors.New("session does not hold that repository")

// ErrNotReference means only a reference checkout can be taken up for editing.
// An editing worktree already carries the session's own work.
var ErrNotReference = errors.New("repository is not checked out as reference")

var ErrCheckoutHasWork = errors.New("uncommitted work in the checkout would be overwritten; commit or stash it first")

var ErrReferenceMoved = errors.New("reference checkout has moved off its pinned revision")

// ErrNoBaseBranch means there is nothing to cut a branch from: no base was
// chosen and GitHub reported no default branch, which is what a repository
// without commits looks like.
var ErrNoBaseBranch = errors.New("repository has no branch to work from")

// ErrBranchExists means a branch the caller chose is already in the mirror,
// locally or on the remote. Reusing it would put the session on someone's work.
var ErrBranchExists = errors.New("that branch already exists in the repository")

func invalidRole(role RepoRole, org, name string) error {
	return fmt.Errorf("%w %q for %s/%s", ErrInvalidRole, role, org, name)
}

func outsideSrc(path, org, name string) error {
	return fmt.Errorf("%w: %s/%s at %q", ErrCheckoutOutsideSrc, org, name, path)
}

func linkedCheckout(link, org, name string) error {
	return fmt.Errorf("%w: %s/%s through %q", ErrLinkedCheckout, org, name, link)
}

func hiddenCheckout(folder, org, name string, err error) error {
	return fmt.Errorf("%w: %s/%s; run chmod u+rwx on %q and clean up again: %w", ErrHiddenCheckout, org, name, folder, err)
}

func refuseRepo(err error, org, name string) error {
	return fmt.Errorf("%s/%s: %w", org, name, err)
}

func mismatchedManifest(dir, slug string) error {
	return fmt.Errorf("session directory %q holds the manifest of %q, so nothing was removed", dir, slug)
}

// ErrUnreadableNumstat means git diff --numstat printed a line that is not two counts and a path.
var ErrUnreadableNumstat = errors.New("unreadable git numstat output")

var ErrUnreadableStatus = errors.New("unreadable git status output")

// ErrInvalidConversation means a conversation ID or transcript path is not one a runner writes.
var ErrInvalidConversation = errors.New("invalid conversation record")

// ErrGitStalled means git was stopped after a stretch with nothing on stderr.
var ErrGitStalled = errors.New("git stalled and was stopped")

// gitError is a failed git command, with what it printed.
type gitError struct {
	args   []string
	err    error
	output string
	// stopped means qrouton ended git, so err says why and the output does not.
	stopped bool
}

func (e *gitError) Error() string { return fmt.Sprintf("git %v: %v\n%s", e.args, e.err, e.output) }
func (e *gitError) Unwrap() error { return e.err }

func (e *gitError) reason() string {
	if e.stopped {
		return e.err.Error()
	}
	if reason := gitReason(e.output); reason != "" {
		return reason
	}
	return e.err.Error()
}

// mirrorError reads as one line, for a dialog. GitDetail gives the rest.
type mirrorError struct {
	text string
	err  error
}

func (e *mirrorError) Error() string { return e.text }
func (e *mirrorError) Unwrap() error { return e.err }

// GitDetail is the git command behind err and everything it printed, for a log.
// It is empty when err already says all there is.
func GitDetail(err error) string {
	var short *mirrorError
	if !errors.As(err, &short) {
		return ""
	}
	return short.err.Error()
}
