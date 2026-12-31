package main

import (
	"context"
	"errors"
	"log"
	"os"
	"path/filepath"
	"sync"
	"time"
)

// unfitRetry is how long an installed build that could not start waits for another try.
const unfitRetry = time.Minute

// programs are the files an install replaces. window is nil where there is no
// qrouton-gpui.
type programs struct{ launcher, window os.FileInfo }

func readPrograms(bin string) (found programs) {
	real, err := filepath.EvalSymlinks(bin)
	if err != nil {
		return found
	}
	if found.launcher, err = os.Stat(real); err != nil {
		return programs{}
	}
	found.window, _ = os.Stat(windowBeside(real))
	return found
}

func windowBeside(bin string) string { return filepath.Join(filepath.Dir(bin), gpuiName) }

func (p programs) same(other programs) bool {
	return sameFile(p.launcher, other.launcher) && sameFile(p.window, other.window)
}

func sameFile(a, b os.FileInfo) bool {
	if a == nil || b == nil {
		return a == b
	}
	return os.SameFile(a, b) && a.Size() == b.Size() && a.ModTime().Equal(b.ModTime())
}

// installWatch notices when the program that would replace this daemon changes.
type installWatch struct {
	running string
	// looking keeps a slow check from overlapping the next look.
	looking sync.Mutex

	// mu is never held while a program runs, since a launch takes it.
	mu   sync.Mutex
	bin  string
	seen programs
	// own is the path this daemon started from, and ownSeen the last look at it.
	own     string
	ownSeen programs
	// judged says that seen has been dealt with. A build that could not start is
	// tried again at retryAt, since its repair may leave the program as it was.
	judged  bool
	retryAt time.Time
	// problem is the one last logged.
	problem string
}

func watchInstall(bin, running string) *installWatch {
	now := readPrograms(bin)
	return &installWatch{bin: bin, own: bin, running: running, seen: now, ownSeen: now, judged: true}
}

// installReport says which build is waiting and why it cannot start, or takes both back.
type installReport func(build, problem string)

// launched turns to the build a launcher ran from bin, which this daemon was too
// busy to give way to. A program that waits for the user has now been opened, so
// the launcher's word is taken. Any other is checked on the next look.
func (w *installWatch) launched(bin, build string, tell installReport) {
	w.mu.Lock()
	defer w.mu.Unlock()
	now := readPrograms(bin)
	if bin != w.bin || !now.same(w.seen) {
		tell("", "")
	}
	w.bin, w.seen, w.judged, w.retryAt = bin, now, marked(bin), time.Time{}
	if w.judged {
		tell(build, "")
	}
}

// target is the program that an install or a refused launch last named.
func (w *installWatch) target() string {
	w.mu.Lock()
	defer w.mu.Unlock()
	return w.bin
}

// marked reports whether either program waits for the user to open it.
func marked(bin string) bool {
	real, err := filepath.EvalSymlinks(bin)
	return err == nil && (unopened(real) || unopened(windowBeside(real)))
}

// look runs on each tick. It judges a changed install once two readings agree,
// and says nothing of the one before from the moment it changes.
func (w *installWatch) look(ctx context.Context, tell installReport) {
	if !w.looking.TryLock() {
		return
	}
	defer w.looking.Unlock()
	w.mu.Lock()
	bin, now := w.bin, readPrograms(w.bin)
	own := readPrograms(w.own)
	// An install there counts for more than a program launched from elsewhere.
	if bin != w.own && (now.launcher == nil || !own.same(w.ownSeen)) {
		w.bin, w.seen = w.own, programs{}
		bin, now = w.own, own
	}
	w.ownSeen = own
	if !now.same(w.seen) {
		w.seen, w.judged, w.retryAt = now, false, time.Time{}
		tell("", "")
		w.mu.Unlock()
		return
	}
	waiting := !w.judged && now.launcher != nil && !time.Now().Before(w.retryAt)
	w.mu.Unlock()
	if !waiting {
		return
	}
	build, problem := w.judge(ctx, bin)
	if ctx.Err() != nil {
		return
	}
	w.mu.Lock()
	defer w.mu.Unlock()
	// A launch may have answered meanwhile, or the install carried on.
	if w.judged || w.bin != bin || !readPrograms(bin).same(now) {
		return
	}
	w.judged, w.retryAt = problem == "", time.Now().Add(unfitRetry)
	tell(build, problem)
}

func (w *installWatch) judge(ctx context.Context, bin string) (build, problem string) {
	if marked(bin) {
		return "", ""
	}
	answer, err := checkBuild(ctx, bin)
	switch {
	case ctx.Err() != nil:
		return "", ""
	case errors.Is(err, errNoCheck):
		log.Printf(uncheckedLogFormat, bin, err)
		return "", ""
	case answer.Unfinished:
		log.Printf(unfinishedLogFormat, bin, answer.Build)
		return "", ""
	case err != nil:
		if problem = err.Error(); problem != w.problem {
			w.problem = problem
			log.Printf(unfitLogFormat, answer.Build, err)
		}
		return answer.Build, problem
	case answer.Build == w.running:
		return "", ""
	}
	log.Printf(installedLogFormat, answer.Build)
	return answer.Build, ""
}
