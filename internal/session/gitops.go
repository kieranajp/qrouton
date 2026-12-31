package session

import (
	"bytes"
	"cmp"
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"time"

	"github.com/kieranajp/qrouton/internal/environ"
)

// gitCommand runs git in a session of its own with stdin on the null device, so
// SSH can find no terminal to prompt on and fails with its own message instead.
// Cancelling sends SIGTERM to the whole group, so git removes its lock files and an
// SSH child dies with it; WaitDelay later kills a git that ignores it.
func gitCommand(ctx context.Context, args ...string) *exec.Cmd {
	cmd := environ.Command(ctx, gitBin, args...)
	cmd.Env = append(cmd.Env, gitNoPromptEnv)
	cmd.SysProcAttr = &syscall.SysProcAttr{Setsid: true}
	cmd.Cancel = func() error {
		if err := syscall.Kill(-cmd.Process.Pid, syscall.SIGTERM); errors.Is(err, syscall.ESRCH) {
			return os.ErrProcessDone
		}
		return nil
	}
	cmd.WaitDelay = gitWaitDelay
	return cmd
}

// gitFailed names the context's cause when there is one: a killed git says only
// "signal: killed", which reads the same for a cancel and a stall.
func gitFailed(ctx context.Context, args []string, err error, output []byte) error {
	cause := context.Cause(ctx)
	if cause != nil {
		err = cause
	}
	shown := make([]string, len(args))
	for i, arg := range args {
		shown[i] = withoutSecrets(arg)
	}
	return &gitError{args: shown, err: err, output: withoutSecrets(string(output)), stopped: cause != nil}
}

// withoutSecrets drops the login and the query from every address in text, since either
// can hold a token.
func withoutSecrets(text string) string {
	return addressPattern.ReplaceAllStringFunc(text, func(address string) string {
		bare := strings.TrimRight(address, addressTrail)
		scheme, rest, _ := strings.Cut(bare, "://")
		if i := strings.IndexAny(rest, "?#"); i >= 0 {
			// An @ after this may end a password or sit in a query, so nothing is safe to show.
			if strings.Contains(rest[i:], "@") {
				return scheme + "://" + addressHidden + address[len(bare):]
			}
			rest = rest[:i]
		}
		return scheme + "://" + rest[strings.LastIndex(rest, "@")+1:] + address[len(bare):]
	})
}

// mirrorFailed shortens a failed clone or fetch to one line and keeps git's own error inside.
func mirrorFailed(format string, err error) error {
	var failed *gitError
	if !errors.As(err, &failed) {
		return err
	}
	return &mirrorError{text: fmt.Sprintf(format, failed.reason()), err: err}
}

// gitReason picks the line of git's output that says what went wrong, or is empty. A server's
// own refusal is its first ERROR line. Otherwise the most specific line comes last.
func gitReason(output string) string {
	var specific, general string
	for line := range strings.FieldsFuncSeq(output, func(r rune) bool { return r == '\n' || r == '\r' }) {
		line = strings.TrimSpace(line)
		if line == "" || progressPattern.MatchString(line) || startsWithAny(line, gitChatter) {
			continue
		}
		text := strings.TrimSuffix(gitErrorPrefix.ReplaceAllString(line, ""), ".")
		switch {
		case text == "":
		case strings.HasPrefix(line, gitServerError):
			return text
		case startsWithAny(text, gitGeneralErrors):
			general = cmp.Or(general, text)
		default:
			specific = text
		}
	}
	return cmp.Or(specific, general)
}

func startsWithAny(line string, prefixes []string) bool {
	return slices.ContainsFunc(prefixes, func(prefix string) bool { return strings.HasPrefix(line, prefix) })
}

// lingeredOnly is a git that succeeded while something it started, such as an
// SSH control master, kept its output open past the wait delay.
func lingeredOnly(cmd *exec.Cmd, err error) bool {
	return errors.Is(err, exec.ErrWaitDelay) && cmd.ProcessState != nil && cmd.ProcessState.Success()
}

func git(ctx context.Context, args ...string) error {
	cmd := gitCommand(ctx, args...)
	out, err := cmd.CombinedOutput()
	if err != nil && !lingeredOnly(cmd, err) {
		return gitFailed(ctx, args, err, out)
	}
	return nil
}

// gitOutput returns stdout. On failure the error wraps the *exec.ExitError and
// carries git's stderr.
func gitOutput(ctx context.Context, args ...string) (string, error) {
	cmd := gitCommand(ctx, args...)
	out, err := cmd.Output()
	if err != nil && !lingeredOnly(cmd, err) {
		var stderr []byte
		var exit *exec.ExitError
		if errors.As(err, &exit) {
			stderr = exit.Stderr
		}
		return "", gitFailed(ctx, args, err, stderr)
	}
	return string(out), nil
}

func gitOK(ctx context.Context, args ...string) bool { return gitCommand(ctx, args...).Run() == nil }

// progressPattern matches git's own progress reports — "Receiving objects:  47%
// (1234/2626)" — which it writes to stderr in carriage-return-separated
// updates. The phase name is captured too: a clone runs through four of them,
// and a bar that silently restarts three times reads as a stuck one.
var progressPattern = regexp.MustCompile(`([A-Za-z][A-Za-z ]*):\s+(\d+)%`)

// gitSlow is for clone and fetch, whose callers pass progressFlag: git reports
// progress to a pipe only when asked, and the stall watch depends on hearing it.
func gitSlow(ctx context.Context, onProgress func(phase string, percent int), args ...string) error {
	ctx, stop := context.WithCancelCause(ctx)
	defer stop(nil)
	scanner := &progressScanner{onProgress: onProgress, lastPercent: -1}
	watch := watchForStall(stop)
	defer watch.timer.Stop()
	cmd := gitCommand(ctx, args...)
	cmd.Stderr = io.MultiWriter(watch, scanner)
	err := cmd.Run()
	if err != nil && !lingeredOnly(cmd, err) {
		return gitFailed(ctx, args, err, []byte(scanner.tail()))
	}
	return nil
}

// stallWatch stops git once stderr has been quiet for longer than its window:
// the longer one before the first byte, while SSH may still be authenticating.
type stallWatch struct {
	timer *time.Timer
	next  time.Duration
	heard atomic.Bool
}

func watchForStall(stop context.CancelCauseFunc) *stallWatch {
	first, next := gitFirstOutputStall, gitOutputStall
	w := &stallWatch{next: next}
	w.timer = time.AfterFunc(first, func() {
		if w.heard.Load() {
			stop(fmt.Errorf("%w: "+gitOutputStallText, ErrGitStalled, next))
			return
		}
		stop(fmt.Errorf("%w: "+gitFirstOutputStallText, ErrGitStalled, first))
	})
	return w
}

func (w *stallWatch) Write(p []byte) (int, error) {
	if len(p) > 0 {
		w.heard.Store(true)
		w.timer.Reset(w.next)
	}
	return len(p), nil
}

// progressScanner takes git's stderr as it arrives rather than by line: git
// separates updates with carriage returns, so a line scanner would deliver one
// enormous line at the end and report nothing until then. The capped tail is
// for error reporting: git says what went wrong last.
type progressScanner struct {
	onProgress  func(phase string, percent int)
	tailText    []byte
	cut         bool
	lastPhase   string
	lastPercent int
	lastEmit    time.Time
}

func (s *progressScanner) Write(p []byte) (int, error) {
	chunk := string(p)
	s.tailText = append(s.tailText, p...)
	if extra := len(s.tailText) - progressTailLimit; extra > 0 {
		s.cut = true
		s.tailText = slices.Delete(s.tailText, 0, extra)
	}
	if s.onProgress == nil {
		return len(p), nil
	}
	if phase, percent, ok := lastProgress(chunk); ok && (phase != s.lastPhase || percent != s.lastPercent) {
		// Rate limiting before fan-out prevents a slow consumer from throttling git.
		// Phase changes and completion always pass so progress cannot stick short.
		if percent == progressComplete || phase != s.lastPhase ||
			time.Since(s.lastEmit) >= progressEmitInterval {
			s.lastEmit = time.Now()
			s.onProgress(phase, percent)
		}
		s.lastPhase, s.lastPercent = phase, percent
	}
	return len(p), nil
}

// tail starts at a whole line. A cut one could begin inside an address, where
// withoutSecrets would no longer recognise the password.
func (s *progressScanner) tail() string {
	text := s.tailText
	if s.cut {
		text = text[bytes.IndexAny(text, "\r\n")+1:]
		if len(text) == len(s.tailText) {
			return ""
		}
	}
	return strings.TrimSpace(string(text))
}

// lastProgress reports the most recent phase and percentage in a chunk of git's
// stderr; a chunk may carry several updates and only the newest is worth drawing.
func lastProgress(chunk string) (string, int, bool) {
	matches := progressPattern.FindAllStringSubmatch(chunk, -1)
	if len(matches) == 0 {
		return "", 0, false
	}
	last := matches[len(matches)-1]
	percent, err := strconv.Atoi(last[2])
	if err != nil {
		return "", 0, false
	}
	return strings.TrimSpace(last[1]), percent, true
}

func mirrorPath(root, org, repo string) string {
	return filepath.Join(root, mirrorsDirName, org, repo+gitDirSuffix)
}

// ensureMirror clones a bare mirror on first use, otherwise fetches. Remote heads stay under
// refs/remotes so pruning cannot touch session branches; the clone-seeded local default branch
// is advanced separately after each fetch.
func ensureMirror(ctx context.Context, root, org, repo, url, defaultBranch string, onProgress func(phase string, percent int)) error {
	mp := mirrorPath(root, org, repo)
	unlock, err := lockMirror(ctx, mp)
	if err != nil {
		return err
	}
	defer unlock()
	if _, err := os.Stat(mp); os.IsNotExist(err) {
		if err := cloneMirror(ctx, url, mp, onProgress); err != nil {
			return mirrorFailed(cloneFailedFormat, err)
		}
	}
	return mirrorFailed(fetchFailedFormat, fetchMirror(ctx, mp, defaultBranch, onProgress))
}

func fetchMirror(ctx context.Context, mp, defaultBranch string, onProgress func(phase string, percent int)) error {
	// Set the remote-tracking-only refspec on every call, not just right after clone: a bare
	// clone configures no fetch refspec, so an interrupted first run (or a failed config step)
	// would otherwise leave a mirror that never populates refs/remotes/origin/* — worktree
	// creation then fails on every resume and never self-heals. This is idempotent.
	if err := git(ctx, dirFlag, mp, configCmd, fetchRefspecKey, fetchRefspec); err != nil {
		return err
	}
	if err := gitSlow(ctx, onProgress, dirFlag, mp, fetchCmd, pruneFlag, progressFlag, remoteName); err != nil {
		return err
	}
	if defaultBranch == "" {
		return nil
	}
	return git(ctx, dirFlag, mp, updateRefCmd, localBranchRef+defaultBranch, remoteRefPrefix+defaultBranch)
}

// mirrorLocks holds one slot per mirror path. Sessions share mirrors, and two adds
// cloning the same one would remove each other's partial clone.
var mirrorLocks sync.Map

func lockMirror(ctx context.Context, mp string) (func(), error) {
	slot, _ := mirrorLocks.LoadOrStore(mp, make(chan struct{}, 1))
	select {
	case slot.(chan struct{}) <- struct{}{}:
		return func() { <-slot.(chan struct{}) }, nil
	case <-ctx.Done():
		return nil, context.Cause(ctx)
	}
}

// cloneMirror clones beside the mirror and renames into place, so a clone that
// is killed part-way leaves no mirror for a later add to take as complete.
func cloneMirror(ctx context.Context, url, mp string, onProgress func(phase string, percent int)) error {
	partial := mp + partialCloneSuffix
	if err := os.RemoveAll(partial); err != nil {
		return err
	}
	err := gitSlow(ctx, onProgress, cloneCmd, bareFlag, progressFlag, url, partial)
	if err == nil {
		err = os.Rename(partial, mp)
	}
	if err != nil {
		_ = os.RemoveAll(partial)
	}
	return err
}

func addWorktree(ctx context.Context, mirror, path, branch, startRef string) error {
	if err := git(ctx, dirFlag, mirror, worktreeCmd, worktreePrune); err != nil {
		return err
	}
	if mirrorHasBranch(ctx, mirror, branch) {
		return gitWorktreeAdd(ctx, mirror, path, branch)
	}
	return gitWorktreeAdd(ctx, mirror, branchFlag, branch, path, startRef)
}

// gitWorktreeAdd records relative paths both ways, so a session root that moves
// or is read on another machine keeps its checkouts. A git before 2.48 cannot, and
// rejects the flag before doing anything, so its checkouts work only where they are.
func gitWorktreeAdd(ctx context.Context, mirror string, args ...string) error {
	add := []string{dirFlag, mirror, worktreeCmd, worktreeAdd}
	err := git(ctx, slices.Concat(add, []string{relativePathsFlag}, args)...)
	var exit *exec.ExitError
	if errors.As(err, &exit) && exit.ExitCode() == gitUsageExit {
		return git(ctx, slices.Concat(add, args)...)
	}
	return err
}

// removeHalfMadeWorktree runs on a context of its own, since the add's may be
// the one that was cancelled.
func removeHalfMadeWorktree(mirror, path string) {
	ctx, cancel := context.WithTimeout(context.Background(), worktreeCleanupTimeout)
	defer cancel()
	_ = git(ctx, dirFlag, mirror, worktreeCmd, worktreeRemove, forceFlag, path)
	_ = os.RemoveAll(path)
	_ = git(ctx, dirFlag, mirror, worktreeCmd, worktreePrune)
}

// deleteBranch runs on a context of its own, since the assembly's may be the
// one that was cancelled.
func deleteBranch(mirror, branch string) {
	ctx, cancel := context.WithTimeout(context.Background(), worktreeCleanupTimeout)
	defer cancel()
	_ = git(ctx, dirFlag, mirror, updateRefCmd, deleteFlag, localBranchRef+branch)
}

// mirrorHasBranch reports whether qrouton has already cut this session branch in
// the mirror, which is what a resume after a prune finds.
func mirrorHasBranch(ctx context.Context, mirror, branch string) bool {
	return gitOK(ctx, dirFlag, mirror, showRefCmd, verifyFlag, quietLongFlag, localBranchRef+branch)
}
