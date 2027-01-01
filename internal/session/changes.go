package session

import (
	"bytes"
	"context"
	"crypto/sha256"
	"encoding/binary"
	"encoding/hex"
	"errors"
	"hash"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"sync"
	"time"

	"golang.org/x/sys/unix"
)

const (
	// maxListedFiles is how many of one repository's files are named. All are counted.
	maxListedFiles = 500
	// maxReadBytes is how much of one repository's content is read. Past it the
	// repository is unchecked.
	maxReadBytes   = 1 << 30
	changesTimeout = 20 * time.Second
)

type FileState string

const (
	FileChanged FileState = "changed"
	FileNew     FileState = "new"
	FileDeleted FileState = "deleted"
)

// UncommittedFile is one path in a checkout, in whatever bytes the disk holds.
type UncommittedFile struct {
	Path  string
	State FileState
}

type RepoChanges struct {
	Name  string
	Total int
	Files []UncommittedFile
}

// Changes is what removing a session would lose.
type Changes struct {
	Repos []RepoChanges
	// Unchecked names the repositories that hold something nobody could read. One can
	// also be in Repos, with the part that was readable.
	Unchecked []string
	// State is a fingerprint of everything found, past the files that are named.
	State string
}

func (c Changes) Clean() bool { return len(c.Repos) == 0 && len(c.Unchecked) == 0 }

// FindChanges lists the uncommitted files in the session in dir. A repository that
// cannot be read in time is named, and the others are still listed.
func FindChanges(ctx context.Context, root, dir string) (Changes, error) {
	m, err := Load(dir)
	if err != nil {
		return Changes{}, err
	}
	if base := filepath.Base(dir); m.Slug != base {
		return Changes{}, mismatchedManifest(base, m.Slug)
	}
	dir = filepath.Join(root, m.Slug)
	if linkedSession(dir) {
		m.Repos = nil
	}
	ctx, cancel := context.WithTimeout(ctx, changesTimeout)
	defer cancel()
	checked := make([]checkoutChanges, len(m.Repos))
	var checks sync.WaitGroup
	for i, repo := range m.Repos {
		if repo.WorktreePath == "" {
			continue
		}
		checks.Go(func() { checked[i] = checkoutFiles(ctx, repo.Dir(dir)) })
	}
	checks.Wait()

	var found Changes
	state := sha256.New()
	for i, repo := range m.Repos {
		name, checkout := repo.Org+repoIDSeparator+repo.Name, checked[i]
		if total := len(checkout.files); total > 0 {
			files := checkout.files[:min(total, maxListedFiles)]
			found.Repos = append(found.Repos, RepoChanges{Name: name, Total: total, Files: files})
		}
		if checkout.unread {
			found.Unchecked = append(found.Unchecked, name)
		}
		if len(checkout.files) > 0 || checkout.unread {
			record(state, name, strconv.FormatBool(checkout.unread), checkout.print)
		}
	}
	found.State = hex.EncodeToString(state.Sum(nil))
	return found, nil
}

type checkoutChanges struct {
	files  []UncommittedFile
	print  string
	unread bool
}

func checkoutFiles(ctx context.Context, path string) checkoutChanges {
	if _, err := os.Stat(path); os.IsNotExist(err) {
		return checkoutChanges{}
	}
	entries, whole, err := statusEntries(ctx, path)
	if err != nil {
		return checkoutChanges{unread: true}
	}
	found := readEntries(ctx, path, entries)
	found.unread = found.unread || !whole
	return found
}

func readEntries(ctx context.Context, path string, entries []statusEntry) checkoutChanges {
	var found checkoutChanges
	print := &treePrint{Hash: sha256.New(), left: maxReadBytes}
	checkout, err := os.Open(path)
	if err != nil {
		return checkoutChanges{unread: true}
	}
	defer checkout.Close()
	for _, entry := range entries {
		record(print, entry.path, entry.detail)
		inside, err := print.recordTree(ctx, checkout, entry.path)
		found.unread = found.unread || err != nil
		if !entry.nested || len(inside) == 0 {
			inside = []string{entry.path}
		}
		for _, file := range inside {
			found.files = append(found.files, UncommittedFile{Path: file, State: entry.state})
		}
	}
	found.unread = found.unread || print.unread
	if ctx.Err() != nil {
		// How far it got differs each time, and a state that never settles cannot be confirmed.
		found.unread = true
		print.Reset()
		for _, entry := range entries {
			record(print, entry.path, entry.detail)
		}
	}
	found.print = string(print.Sum(nil))
	return found
}

type statusEntry struct {
	path string
	// detail is git's own account of the entry, with the staged content's hash.
	detail string
	state  FileState
	// nested is a repository inside the checkout, which git names but does not list.
	nested bool
}

// statusEntries reads git's status, sorted by path. It is not whole when git skipped
// something it could not open.
func statusEntries(ctx context.Context, path string) (entries []statusEntry, whole bool, err error) {
	cmd := gitCommand(ctx, noOptionalLocksFlag, configFlag, noMonitorConfig, dirFlag, path, statusCmd, porcelainV2Flag, nulFlag,
		allUntrackedFlag, noRenamesFlag, everySubmoduleFlag)
	// Without a ceiling, a checkout that lost its git data is answered for by any
	// repository around it.
	cmd.Env = append(cmd.Env, englishEnv, ceilingEnv+filepath.Dir(path))
	var out, complaints bytes.Buffer
	cmd.Stdout, cmd.Stderr = &out, &complaints
	if err := cmd.Run(); err != nil && !lingeredOnly(cmd, err) {
		return nil, false, err
	}
	found := map[string]statusEntry{}
	for line := range strings.SplitSeq(out.String(), "\x00") {
		if line == "" {
			continue
		}
		entry, err := parseStatusEntry(line)
		if err != nil {
			return nil, false, err
		}
		// Taken out of the index but left on disk, a file is both deleted and new.
		if twin, ok := found[entry.path]; ok {
			entry.detail, entry.state = twin.detail+entry.detail, FileChanged
		}
		found[entry.path] = entry
	}
	for _, entry := range found {
		entries = append(entries, entry)
	}
	slices.SortFunc(entries, func(a, b statusEntry) int { return strings.Compare(a.path, b.path) })
	return entries, !skippedSomething(complaints.String()), nil
}

func skippedSomething(complaints string) bool {
	for line := range strings.Lines(complaints) {
		if startsWithAny(line, gitSkipped) {
			return true
		}
	}
	return false
}

func parseStatusEntry(line string) (statusEntry, error) {
	if path, ok := strings.CutPrefix(line, "? "); ok {
		return statusEntry{path: path, detail: "?", state: FileNew, nested: strings.HasSuffix(path, "/")}, nil
	}
	fields := map[byte]int{'1': 9, 'u': 11}[line[0]]
	parts := strings.SplitN(line, " ", fields)
	if fields == 0 || len(parts) != fields {
		return statusEntry{}, ErrUnreadableStatus
	}
	entry := statusEntry{path: parts[fields-1], detail: strings.Join(parts[:fields-1], " "), state: FileChanged}
	switch xy := parts[1]; {
	case line[0] == 'u':
	case strings.Contains(xy, "A"):
		entry.state = FileNew
	case strings.Contains(xy, "D"):
		entry.state = FileDeleted
	}
	return entry, nil
}

// treePrint is a fingerprint of files and what is in them.
type treePrint struct {
	hash.Hash
	// left is how many more bytes may be read.
	left int64
	// unread is whether the content of some file is missing from it.
	unread bool
}

// recordTree adds what is on disk at rel, and everything beneath it, to print. It names
// the files beneath, except git's own. Each is looked up in its open parent, because a whole
// path could lead through a folder that is now a link.
func (print *treePrint) recordTree(ctx context.Context, checkout *os.File, rel string) (inside []string, err error) {
	rel = filepath.Clean(rel)
	parents := strings.Split(rel, string(filepath.Separator))
	folder, name := checkout, parents[len(parents)-1]
	for _, parent := range parents[:len(parents)-1] {
		if err := ctx.Err(); err != nil {
			return nil, err
		}
		next, err := openIn(folder, parent, unix.O_DIRECTORY)
		if noFolder(err) {
			record(print, "absent")
			return nil, nil
		}
		if err != nil {
			return nil, err
		}
		defer next.Close()
		folder = next
	}
	err = print.recordIn(ctx, folder, name, rel, &inside)
	return inside, err
}

// recordIn records the item called name in folder, which is at within in the checkout.
func (print *treePrint) recordIn(ctx context.Context, folder *os.File, name, within string, inside *[]string) error {
	if err := ctx.Err(); err != nil {
		return err
	}
	var info unix.Stat_t
	if err := unix.Fstatat(int(folder.Fd()), name, &info, unix.AT_SYMLINK_NOFOLLOW); errors.Is(err, unix.ENOENT) {
		record(print, "absent")
		return nil
	} else if err != nil {
		return err
	}
	content, kind := "", info.Mode&unix.S_IFMT
	switch kind {
	case unix.S_IFREG:
		content = print.read(ctx, folder, name, &info)
	case unix.S_IFLNK:
		target := make([]byte, unix.PathMax)
		n, err := unix.Readlinkat(int(folder.Fd()), name, target)
		if err != nil {
			return err
		}
		content = string(target[:n])
	}
	record(print, within, strconv.FormatUint(uint64(info.Mode), 8), strconv.FormatInt(info.Size, 10),
		strconv.FormatInt(info.Mtim.Nano(), 10), content)
	if kind != unix.S_IFDIR {
		if !slices.Contains(strings.Split(within, string(filepath.Separator)), gitDirSuffix) {
			*inside = append(*inside, within)
		}
		return nil
	}
	opened, err := openIn(folder, name, unix.O_DIRECTORY)
	if err != nil {
		return err
	}
	defer opened.Close()
	names, err := opened.Readdirnames(-1)
	if err != nil {
		return err
	}
	slices.Sort(names)
	for _, name := range names {
		if err := print.recordIn(ctx, opened, name, filepath.Join(within, name), inside); err != nil {
			return err
		}
	}
	return nil
}

// openIn opens what is called name in folder, unless that is a link. It never waits on a pipe.
func openIn(folder *os.File, name string, flags int) (*os.File, error) {
	for {
		fd, err := unix.Openat(int(folder.Fd()), name, unix.O_RDONLY|unix.O_NONBLOCK|unix.O_NOFOLLOW|unix.O_CLOEXEC|flags, 0)
		if errors.Is(err, unix.EINTR) {
			continue
		}
		if err != nil {
			return nil, err
		}
		return os.NewFile(uintptr(fd), name), nil
	}
}

// noFolder is whether a folder could not be opened because there is none by that name.
func noFolder(err error) bool {
	return errors.Is(err, unix.ENOENT) || errors.Is(err, unix.ENOTDIR) || errors.Is(err, unix.ELOOP)
}

// read returns a digest of a regular file in folder, or nothing if it is not read whole.
func (print *treePrint) read(ctx context.Context, folder *os.File, name string, listed *unix.Stat_t) string {
	if listed.Size > print.left {
		print.unread = true
		return ""
	}
	print.left -= listed.Size
	digest := sha256.New()
	if !readFile(ctx, digest, folder, name, listed) {
		print.unread = true
		return ""
	}
	return string(digest.Sum(nil))
}

func readFile(ctx context.Context, to io.Writer, folder *os.File, name string, listed *unix.Stat_t) bool {
	file, err := openIn(folder, name, 0)
	if err != nil {
		return false
	}
	defer file.Close()
	// Something else may have taken its place since it was listed.
	var opened unix.Stat_t
	if err := unix.Fstat(int(file.Fd()), &opened); err != nil || opened.Mode != listed.Mode ||
		opened.Dev != listed.Dev || opened.Ino != listed.Ino {
		return false
	}
	n, err := io.Copy(to, io.LimitReader(untilDone{ctx, file}, listed.Size+1))
	return err == nil && n == listed.Size
}

// untilDone reads until its context ends.
type untilDone struct {
	ctx context.Context
	io.Reader
}

func (u untilDone) Read(p []byte) (int, error) {
	if err := u.ctx.Err(); err != nil {
		return 0, err
	}
	return u.Reader.Read(p)
}

// record writes each field with its length, so that no two lists of fields are alike.
func record(to hash.Hash, fields ...string) {
	for _, field := range fields {
		_ = binary.Write(to, binary.BigEndian, uint64(len(field)))
		_, _ = to.Write([]byte(field))
	}
}
