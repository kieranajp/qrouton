package session

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strings"
	"time"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/randomid"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

// assemblingMarker is written first during assembly and removed after the
// manifest lands, so a directory it survives in was abandoned mid-assembly
// (e.g. the process was killed) and is safe to reclaim.
const assemblingMarker = ".qrouton-assembling"

// Abandoned reports whether dir is a half-assembled session directory left
// behind by an interrupted run: it carries the assembly marker but no manifest.
func Abandoned(dir string) bool {
	if _, err := os.Stat(sessionpaths.Manifest(dir)); err == nil {
		return false
	}
	_, err := os.Stat(filepath.Join(dir, assemblingMarker))
	return err == nil
}

var nonSlug = regexp.MustCompile(`[^a-z0-9]+`)

func Slugify(s string) string {
	return strings.Trim(nonSlug.ReplaceAllString(strings.ToLower(s), slugSeparator), slugSeparator)
}

func SessionSlug(name, entropy string) string {
	base := Slugify(name)
	suffix := Slugify(entropy)
	if base == "" || suffix == "" {
		return base
	}
	return base + slugSeparator + suffix
}

func NewEntropy() string { return randomid.Hex(sessionEntropyBytes) }

// CreateRequest is the work a session is being assembled for. Only Name is
// required: a scratch session has no repositories, no ticket and no prefix.
type CreateRequest struct {
	Name        string
	Slug        string
	Description string
	// Ticket is the external issue this work came from, if any.
	Ticket string
	// Prefix is the branch prefix editing repositories are cut with.
	Prefix string
	// Branch names the session branch outright and must be new to every
	// editing repository, where otherwise Prefix and the slug make one.
	Branch string
	// Mode selects the runner's starting system prompt.
	Mode SessionMode
	// Runner is the coding agent this session is assembled with, so every later
	// boot starts the one that was chosen. Empty takes the workbench's own.
	Runner  string
	Profile string
	Repos   []RepoSelection
	// InitialPrompt is an external request the first runner launch receives. It
	// is carried in a private one-shot file rather than becoming durable
	// manifest state, so the runner consumes it exactly once.
	InitialPrompt string
	// Context, when set, is written privately to the session's start context
	// file before the manifest, so a resumable session never lacks it.
	Context []byte
	// Entropy is the suffix Slug ends with, if any, which a collision re-rolls.
	Entropy string
	Start   *StartRecord
}

// Create is the role-aware assembly entry point. Progress reports the start and
// outcome of each real mirror, worktree, scaffold, and manifest operation.
func Create(ctx context.Context, cfg *config.Config, req CreateRequest, progress ProgressFunc) (string, error) {
	slug := Slugify(req.Slug)
	if slug == "" {
		slug = Slugify(req.Name)
	}
	thoughts, notice := routeThoughts(cfg, req.Repos)
	if thoughts.ID != config.DefaultThoughtsID && slug != "" {
		slug = freeSlug(cfg.Root, thoughts.Path, slug, req.Entropy)
	}
	dir := filepath.Join(cfg.Root, slug)
	if err := os.Mkdir(dir, dirMode); err != nil {
		// Reclaim only directories our own interrupted assembly left behind —
		// never a user's directory that merely shares the slug.
		if !os.IsExist(err) || !Abandoned(dir) {
			return "", err
		}
		if err := os.RemoveAll(dir); err != nil {
			return "", err
		}
		if err := os.Mkdir(dir, dirMode); err != nil {
			return "", err
		}
	}
	manifestComplete := false
	var made undo
	defer func() {
		if !manifestComplete {
			made.run()
			_ = os.RemoveAll(dir)
		}
	}()
	if err := os.WriteFile(filepath.Join(dir, assemblingMarker), nil, fileMode); err != nil {
		return "", err
	}
	if err := QueueAgentNotice(dir, notice); err != nil {
		return "", err
	}
	if strings.TrimSpace(req.InitialPrompt) != "" {
		if err := sessionpaths.MakeDir(dir); err != nil {
			return "", err
		}
		if err := os.WriteFile(sessionpaths.InitialPrompt(dir), []byte(req.InitialPrompt), privateFileMode); err != nil {
			return "", err
		}
	}

	m := Manifest{SchemaVersion: manifestSchemaVersion, Name: req.Name, Slug: slug, Description: req.Description,
		TicketURL: req.Ticket, Mode: req.Mode.effective(), Runner: req.Runner, Profile: req.Profile, CreatedAt: time.Now(), ThoughtsRoot: thoughts.ID}
	if req.Start != nil {
		record := *req.Start
		m.Start = &record
	}
	var err error
	branch, newBranch := GeneratedBranch(req.Prefix, slug), req.Branch != ""
	if newBranch {
		branch = req.Branch
	}
	if m, err = composeRepos(ctx, cfg, m, req.Repos, branch, newBranch, progress, &made); err != nil {
		return "", err
	}

	steps := reporter{fn: progress}
	home := filepath.Join(thoughts.Path, slug)
	if err := steps.step(ProgressScaffold, func(func(string, int)) error {
		for _, d := range scaffoldDirs {
			if err := os.MkdirAll(filepath.Join(home, sessionpaths.SharedDirName, d), dirMode); err != nil {
				return err
			}
		}
		if err := os.Symlink(ThoughtsLink(cfg.Root, dir, home), sessionpaths.ThoughtsLink(dir)); err != nil {
			return err
		}
		if req.Context == nil {
			return nil
		}
		return os.WriteFile(sessionpaths.StartContext(dir), req.Context, privateFileMode)
	}); err != nil {
		return "", err
	}

	if err := steps.step(ProgressManifest, func(func(string, int)) error {
		iconPicks.Lock()
		defer iconPicks.Unlock()
		m.Icon = pickIcon(cfg.Root, slug)
		if err := WriteManifest(dir, m); err != nil {
			return err
		}
		manifestComplete = true
		_ = os.Remove(filepath.Join(dir, assemblingMarker))
		return nil
	}); err != nil {
		return "", err
	}
	return dir, nil
}

// GeneratedBranch is the session branch when the caller chooses none.
func GeneratedBranch(prefix, slug string) string { return prefix + branchSeparator + slug }

// ThoughtsHeld reports whether the thoughts home a session with this slug would
// link to already exists, such as one a removed session left behind.
func ThoughtsHeld(cfg *config.Config, sels []RepoSelection, slug string) bool {
	thoughts, _ := routeThoughts(cfg, sels)
	return taken(filepath.Join(thoughts.Path, slug))
}

// BranchHeld reports whether any editing repository's mirror already holds the
// branch, locally or as of its last fetch. A mirror not yet cloned holds none.
func BranchHeld(ctx context.Context, cfg *config.Config, sels []RepoSelection, branch string) bool {
	for _, sel := range sels {
		if sel.Role.IsEditing() && branchTaken(ctx, mirrorPath(cfg.Root, sel.Repo.Org, sel.Repo.Name), branch) {
			return true
		}
	}
	return false
}

// routeThoughts falls back to the default root, with a notice for the agent,
// when the root the repos map to is missing.
func routeThoughts(cfg *config.Config, sels []RepoSelection) (config.ThoughtsRoot, string) {
	orgs := make([]string, len(sels))
	for i, sel := range sels {
		orgs[i] = sel.Repo.Org
	}
	root := cfg.RouteThoughts(orgs)
	if root.ID == config.DefaultThoughtsID {
		return root, ""
	}
	if info, err := os.Stat(root.Path); err != nil || !info.IsDir() {
		return cfg.ThoughtsRoots()[0], fmt.Sprintf(missingThoughtsRootNotice, root.ID, root.Path)
	}
	return root, ""
}

// freeSlug re-rolls the entropy suffix until neither the sessions root nor a
// shared thoughts root holds the slug, so two sessions never merge there.
func freeSlug(sessions, thoughts, slug, entropy string) string {
	base := slug
	if suffix := Slugify(entropy); suffix != "" {
		base = strings.TrimSuffix(slug, slugSeparator+suffix)
	}
	for taken(filepath.Join(thoughts, slug)) || taken(filepath.Join(sessions, slug)) {
		slug = SessionSlug(base, NewEntropy())
	}
	return slug
}

func taken(path string) bool {
	_, err := os.Lstat(path)
	return err == nil
}

// ThoughtsLink is relative under the sessions root or a shared user home, so it
// survives a moved root or a machine whose home has another absolute path.
func ThoughtsLink(root, dir, home string) string {
	user, err := os.UserHomeDir()
	if within(root, home) || (err == nil && within(user, root) && within(user, home)) {
		if link, err := filepath.Rel(dir, home); err == nil {
			return link
		}
	}
	return home
}

func within(parent, path string) bool {
	rel, err := filepath.Rel(parent, path)
	return err == nil && filepath.IsLocal(rel)
}

func materialise(ctx context.Context, cfg *config.Config, dir string, sel RepoSelection, branch string, newBranch bool, worktreePath string, progress ProgressFunc, made *undo) (ManifestRepo, error) {
	r := sel.Repo
	role := sel.Role.Effective()
	if role != RepoRoleEditing && role != RepoRoleReference {
		return ManifestRepo{}, invalidRole(role, r.Org, r.Name)
	}
	if sel.Base == "" && r.DefaultBranch == "" {
		return ManifestRepo{}, refuseRepo(ErrNoBaseBranch, r.Org, r.Name)
	}
	url := sshURL(r.Org, r)
	rep := reporter{fn: progress, repo: &r, role: role}
	if err := rep.step(ProgressMirror, func(advance func(string, int)) error {
		return ensureMirror(ctx, cfg.Root, r.Org, r.Name, url, r.DefaultBranch, advance)
	}); err != nil {
		return ManifestRepo{}, err
	}
	mr := ManifestRepo{Name: r.Name, Org: r.Org, Role: role, DefaultBranch: r.DefaultBranch,
		BaseBranch: sel.Base, WorktreePath: worktreePath, SSHURL: url}
	from := mr.BaseRef()
	mirror := mirrorPath(cfg.Root, r.Org, r.Name)
	path := filepath.Join(dir, worktreePath)
	_, statErr := os.Lstat(path)
	// A directory that was there before the step is not this add's to remove.
	fresh := os.IsNotExist(statErr)
	err := rep.step(ProgressWorktree, func(func(string, int)) error {
		if role != RepoRoleReference {
			if newBranch && branchTaken(ctx, mirror, branch) {
				return refuseRepo(ErrBranchExists, r.Org, r.Name)
			}
			mr.Branch = branch
			cut := !mirrorHasBranch(ctx, mirror, branch)
			made.add(func() {
				removeHalfMadeWorktree(mirror, path)
				if cut {
					deleteBranch(mirror, branch)
				}
			})
			return addWorktree(ctx, mirror, path, branch, from)
		}
		revision, err := resolveRevision(ctx, mirror, from)
		if err != nil {
			return err
		}
		mr.Revision = revision
		made.add(func() { removeHalfMadeWorktree(mirror, path) })
		return addDetachedWorktree(ctx, mirror, path, revision)
	})
	if err != nil {
		if fresh {
			removeHalfMadeWorktree(mirror, path)
		}
		return ManifestRepo{}, err
	}
	return mr, nil
}

// ComposeRepos materialises the selected repositories into m — mirrors,
// worktrees, manifest entries — without writing the manifest, so a caller can
// fold repos, mode, and an escalation outcome into one atomic write. branch is
// the session branch editing repositories are cut on.
func ComposeRepos(ctx context.Context, cfg *config.Config, m Manifest, sels []RepoSelection, branch string, progress ProgressFunc) (Manifest, error) {
	return composeRepos(ctx, cfg, m, sels, branch, false, progress, nil)
}

// undo takes back what an assembly made in the shared mirrors before its
// manifest landed: the worktrees it registered and the branches it cut.
type undo []func()

func (u *undo) add(f func()) {
	if u != nil {
		*u = append(*u, f)
	}
}

func (u undo) run() {
	for i := len(u) - 1; i >= 0; i-- {
		u[i]()
	}
}

func composeRepos(ctx context.Context, cfg *config.Config, m Manifest, sels []RepoSelection, branch string, newBranch bool, progress ProgressFunc, made *undo) (Manifest, error) {
	dir := filepath.Join(cfg.Root, m.Slug)
	if err := os.MkdirAll(sessionpaths.Src(dir), dirMode); err != nil {
		return m, err
	}
	nameCounts := make(map[string]int, len(m.Repos)+len(sels))
	for _, r := range m.Repos {
		nameCounts[r.Name]++
	}
	for _, sel := range sels {
		nameCounts[sel.Repo.Name]++
	}
	for _, sel := range sels {
		// Existing repositories retain their worktree, branch, and uncommitted work.
		// Skipping them also keeps name-collision handling from cloning duplicates.
		if hasRepo(m.Repos, sel.Repo.Org, sel.Repo.Name) {
			continue
		}
		worktreePath := filepath.Join(sessionpaths.SrcDirName, sel.Repo.Name)
		if nameCounts[sel.Repo.Name] > 1 {
			worktreePath = filepath.Join(sessionpaths.SrcDirName, Slugify(sel.Repo.Org+slugSeparator+sel.Repo.Name))
		}
		mr, err := materialise(ctx, cfg, dir, sel, branch, newBranch, worktreePath, progress, made)
		if err != nil {
			return m, err
		}
		m.Repos = append(m.Repos, mr)
	}
	return m, nil
}

func MergeRepos(m Manifest, repos []ManifestRepo) Manifest {
	for _, repo := range repos {
		if !hasRepo(m.Repos, repo.Org, repo.Name) {
			m.Repos = append(m.Repos, repo)
		}
	}
	return m
}

func hasRepo(repos []ManifestRepo, org, name string) bool {
	return indexOfRepo(repos, org, name) >= 0
}

// HeadRevision is the full SHA a worktree's HEAD points at.
func HeadRevision(worktree string) (string, error) {
	return resolveRevision(context.Background(), worktree, headRef)
}

func resolveRevision(ctx context.Context, mirror, ref string) (string, error) {
	out, err := gitOutput(ctx, dirFlag, mirror, revParseCmd, verifyFlag, ref+commitRefSuffix)
	if err != nil {
		return "", err
	}
	return strings.TrimSpace(out), nil
}

func addDetachedWorktree(ctx context.Context, mirror, path, revision string) error {
	if err := git(ctx, dirFlag, mirror, worktreeCmd, worktreePrune); err != nil {
		return err
	}
	return gitWorktreeAdd(ctx, mirror, detachFlag, path, revision)
}

func sshURL(org string, r github.Repo) string {
	if r.SSHURL != "" {
		return r.SSHURL
	}
	return fmt.Sprintf(sshURLFormat, org, r.Name)
}
