// Package status derives what the workbench window can say about a session.
// Every field comes from the manifest, from disk or from git; nothing here
// infers what the agent is doing.
package status

import (
	"context"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/kieranajp/qrouton/internal/kinds"
	"github.com/kieranajp/qrouton/internal/markdown"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

// Fields is the session the workbench window draws around its terminal. Read
// leaves Activity and Sessions empty; Repos carries manifest-backed rows without
// git measurements.
type Fields struct {
	BugReportID     string
	BugReportStatus string
	BugReportLabel  string
	Mode            string
	Identity        string
	Branch          string
	// Slug and Terminal name the session on screen and the conversation a window
	// attaches to, which it has no other way to address.
	Slug                string
	Terminal            string
	Sessions            []SessionRow
	Documents           []Document
	RepositoryDocuments []RepositoryDocuments
	Galleries           []Gallery
	Repos               []RepoStat
	Activity            string
	// Stages is the durable progress the window draws as three marks, read
	// from the latest research document, audit and plan.
	Stages Stages
	// StagesLive marks the stages whose lead is running now. Workbench-side
	// knowledge, so a file read never sets it.
	StagesLive Stages
	// Root is where the session lives on disk, so the window can hand its path
	// over and open it. Empty for a window holding no session.
	Root string
	// Picker means the shown session has an escalation waiting on it. It is
	// workbench-side knowledge, so a file read never sets it.
	Picker bool
	// PickerID names the waiting escalation, so an answer reaches only that one.
	PickerID string
	// Guided is the user's request to switch the shown session to guided.
	// Workbench-side knowledge, so a file read never sets it.
	Guided GuidedSwitch
	// Welcoming means this window is asking the first-run questions, which only a
	// window in an install with no sessions does. Workbench-side knowledge too, so
	// a file read never sets it.
	Welcoming bool
	// Placing means the placement check has misplaced or skipped sessions to
	// show, or the user ran it. Never set while Welcoming.
	Placing  bool
	Stickers []Sticker
	// Profiles are the named profiles of each runner whose sessions can switch profile.
	Profiles       []RunnerProfiles
	SessionSummary SessionSummary
	// PullRequests is workbench-side knowledge fetched from GitHub, so a file
	// read never sets it.
	PullRequests PullRequestList
	SessionBrief SessionBrief
	// Todos are the shown session's open todo items in document order.
	Todos []TodoItem
	// TodoDocuments are the shown session's todo documents, each with its open count.
	TodoDocuments []TodoDocument
}

// GuidedSwitch is one of the Switch phases, or empty when nobody asked. Error is a failed one's reason.
type GuidedSwitch struct {
	Phase string
	Error string
}

// SessionSummary is the manifest's summary as a window reads it. At is RFC 3339,
// or empty when no summary was written.
type SessionSummary struct {
	Text  string
	Stage string
	At    string
}

// SessionBrief carries Markdown unless it came from a legacy plain-text digest.
type SessionBrief struct {
	PlainText bool
	Text      string
	At        string
}

// PullRequestList is the shown session's pull requests. SignedOut means GitHub
// has no working credential, so Items says nothing.
type PullRequestList struct {
	Items     []PullRequest
	SignedOut bool
}

// PullRequest is one row. Repo is org/name.
type PullRequest struct {
	Repo          string    `json:"repo"`
	Number        int       `json:"number"`
	Title         string    `json:"title"`
	URL           string    `json:"url"`
	State         string    `json:"state"`
	Author        string    `json:"author"`
	Review        string    `json:"review"`
	ChecksFailing bool      `json:"checksFailing"`
	UpdatedAt     time.Time `json:"updatedAt"`
}

// EmptyFields is the value every producer starts from. Its lists are empty and
// never nil, since a nil one would compare as a change and be sent again.
func EmptyFields() Fields {
	return Fields{
		Sessions:            []SessionRow{},
		Documents:           []Document{},
		RepositoryDocuments: []RepositoryDocuments{},
		Galleries:           []Gallery{},
		Repos:               []RepoStat{},
		Stickers:            []Sticker{},
		Profiles:            []RunnerProfiles{},
		PullRequests:        PullRequestList{Items: []PullRequest{}},
		Todos:               []TodoItem{},
		TodoDocuments:       []TodoDocument{},
	}
}

// SessionRow is one session under the sessions root. A Terminal means this
// workbench holds a conversation for it; Activity and Docs are all a row claims
// about a session that is not on screen.
type SessionRow struct {
	Name     string
	Slug     string
	Mode     string
	Repos    []SessionRepo
	Terminal string
	Activity string
	Summary  AgentSummary
	Docs     int
	Todos    TodoRollup
	Opened   time.Time
	Sticker  string
	Runner   string
	Profile  string
}

type RunnerProfiles struct {
	Runner   string
	Profiles []Profile
}

type Profile struct {
	ID    string
	Label string
}

// Sticker is one of the user's configured stickers, in rail cycle order.
type Sticker struct {
	ID     string
	Colour string
	Symbol string
	Label  string
}

// Stages is the R, P and I of a session's workflow. Research means the latest
// research document is answered or the latest audit is complete, Plan means a
// plan exists, and Implement means every Verify item in every phase of the
// latest plan is ticked.
type Stages struct {
	Research  bool
	Plan      bool
	Implement bool
}

// AgentSummary is a session row's headline: its root's state, why it needs
// the user, and what it is doing, plus how many agents are live.
type AgentSummary struct {
	Attention string
	Active    int
	Coverage  string
	Running   bool
	State     string
	Reason    string
	Tool      string
	// Stage is the latest stage whose lead is live.
	Stage string
}

// AgentTree is every agent qrouton knows of in a session's current and
// previous run, flat: each node names its parent within its run.
type AgentTree struct {
	Provider      string
	ProviderLabel string
	// ProfileLabel is empty for the runner's default account.
	ProfileLabel string
	// Coverage is an optional note about what the runner can report.
	Coverage string
	Nodes    []AgentNode
}

type AgentNode struct {
	ID     string
	Run    string
	Parent string
	Root   bool
	Type   string
	// Stage is the R, P or I a lead works on, and empty for any other agent.
	Stage       string
	Description string
	TaskName    string
	State       string
	// Reason is the harness's own words for a needs-you or failed state.
	Reason      string
	Tool        string
	Target      string
	Started     time.Time
	Finished    time.Time
	Tokens      int
	LastMessage string
	Files       []string
	// Documents are the workflow artifacts among Files, inside the session.
	Documents []Document
}

type SessionRepo struct {
	Name string
	Role string
}

// Document is one Markdown file under a thoughts folder, its Path relative to
// the session root. ID is the numbered prefix its filename opens with, which is
// how a tab or a menu row names it in the room it has; a loose note has none.
type Document struct {
	Name  string
	Title string
	Path  string
	Kind  string
	ID    string
	At    time.Time
}

type RepositoryDocuments struct {
	Name      string
	Documents []Document
}

// RepoStat is how far one repository has moved, in the window's vocabulary. Path
// is the worktree itself, which the titlebar menu copies and reveals.
type RepoStat struct {
	Name       string
	Role       string
	Path       string
	Commits    int
	Insertions int
	Deletions  int
	Measured   bool
}

// Read reports everything a file read can answer about a session. A root with no
// manifest answers with the session-level fields empty rather than nothing at all.
func Read(root string) Fields {
	return new(Reader).Read(root)
}

type Reader struct {
	mu     sync.Mutex
	titles map[string]cachedTitle
}

func (r *Reader) Read(root string) Fields {
	fields := EmptyFields()
	m, err := session.Load(root)
	if err != nil {
		return fields
	}
	fields.Mode = modeLabel(m)
	fields.Stages = StagesOf(root, m)
	fields.Identity = m.DisplayName()
	fields.Branch = m.Branch()
	fields.Slug = m.Slug
	fields.Repos = manifestRepos(m.Repos)
	r.mu.Lock()
	scan := titleScan{previous: r.titles, next: make(map[string]cachedTitle)}
	fields.Documents = documents(root, &scan)
	fields.RepositoryDocuments = repositoryDocuments(root, m.Repos, &scan)
	r.titles = scan.next
	r.mu.Unlock()
	fields.Galleries = galleries(root)
	fields.Root = root
	fields.SessionSummary = sessionSummary(m.Summary)
	fields.SessionBrief = sessionBrief(root, m.Digest)
	fields.TodoDocuments, fields.Todos = readTodos(root)
	return fields
}

func sessionBrief(root string, d session.Digest) SessionBrief {
	path := sessionpaths.Brief(root)
	info, err := os.Lstat(path)
	if err == nil && info.Mode().IsRegular() {
		data, err := os.ReadFile(path)
		if err != nil || len(data) == 0 {
			return SessionBrief{}
		}
		return SessionBrief{Text: strings.ToValidUTF8(string(data), "�"), At: info.ModTime().UTC().Format(time.RFC3339)}
	}
	if !os.IsNotExist(err) {
		return SessionBrief{}
	}

	out := SessionBrief{Text: d.Text, PlainText: d.Text != ""}
	if !d.At.IsZero() {
		out.At = d.At.Format(time.RFC3339)
	}
	return out
}

func sessionSummary(s session.Summary) SessionSummary {
	out := SessionSummary{Text: s.Text, Stage: s.Stage}
	if !s.At.IsZero() {
		out.At = s.At.Format(time.RFC3339)
	}
	return out
}

func manifestRepos(repos []session.ManifestRepo) []RepoStat {
	out := make([]RepoStat, 0, len(repos))
	for _, repo := range repos {
		out = append(out, RepoStat{
			Name: repo.Org + repoSeparator + repo.Name,
			Role: string(repo.Role.Effective()),
		})
	}
	return out
}

// Repos measures the session's repositories against the branches they were cut
// from. Apart from Read because it shells git, and so polls more slowly.
func Repos(ctx context.Context, root string) []RepoStat {
	m, err := session.Load(root)
	if err != nil {
		return []RepoStat{}
	}
	out := make([]RepoStat, 0, len(m.Repos))
	for _, stat := range session.RepoStats(ctx, filepath.Dir(root), m) {
		out = append(out, RepoStat{
			Name:       stat.Org + repoSeparator + stat.Name,
			Role:       string(stat.Role),
			Path:       stat.Path,
			Commits:    stat.Commits,
			Insertions: stat.Insertions,
			Deletions:  stat.Deletions,
			Measured:   stat.Measured,
		})
	}
	return out
}

func modeLabel(m session.Manifest) string {
	if m.EffectiveMode() == session.ModeRPI {
		return modeRPILabel
	}
	return modeAssistantLabel
}

// Sessions lists every session under the sessions root, most recently opened
// first and never-opened ones last by name. That order seeds the rail once; what
// the rail then draws is the caller's, because a row's position addresses it.
func Sessions(root string) []SessionRow {
	found, err := session.Scan(root)
	if err != nil {
		return []SessionRow{}
	}
	rows := make([]SessionRow, 0, len(found))
	for _, m := range found {
		name := m.DisplayName()
		opened, _ := session.LastOpened(filepath.Join(root, m.Slug))
		rows = append(rows, SessionRow{
			Name: name, Slug: m.Slug, Mode: modeLabel(m),
			Repos: sessionRepos(m), Opened: opened,
			Sticker: string(m.Sticker), Runner: m.Runner, Profile: m.Profile,
			Summary: AgentSummary{Attention: AgentAttentionNone, Coverage: AgentCoverageNone},
			Todos:   TodoRollup{Items: []TodoItem{}},
		})
	}
	sort.Slice(rows, func(i, j int) bool {
		if !rows[i].Opened.Equal(rows[j].Opened) {
			return rows[i].Opened.After(rows[j].Opened)
		}
		return rows[i].Name < rows[j].Name
	})
	return rows
}

// DocumentCounts counts the documents each session holds, by the same listing
// the document menu is drawn from.
func DocumentCounts(root string) map[string]int {
	found, err := session.Scan(root)
	if err != nil {
		return map[string]int{}
	}
	out := make(map[string]int, len(found))
	for _, m := range found {
		out[m.Slug] = len(documents(filepath.Join(root, m.Slug), nil))
	}
	return out
}

func sessionRepos(m session.Manifest) []SessionRepo {
	out := make([]SessionRepo, 0, len(m.Repos))
	for _, r := range m.Repos {
		if !r.Role.IsEditing() {
			continue
		}
		out = append(out, SessionRepo{Name: r.Org + repoSeparator + r.Name, Role: string(session.RepoRoleEditing)})
	}
	return out
}

func documents(root string, scan *titleScan) []Document {
	out := documentsUnder(sessionpaths.ThoughtsLink(root), ".", sessionpaths.ThoughtsDirName, scan, filepath.Base)
	sort.Slice(out, func(i, j int) bool { return out[i].At.After(out[j].At) })
	return out
}

// repositoryDocuments lists repository-owned thoughts in manifest order. An
// empty thoughts directory has no row in the picker.
func repositoryDocuments(root string, repos []session.ManifestRepo, scan *titleScan) []RepositoryDocuments {
	out := []RepositoryDocuments{}
	src := sessionpaths.Src(root)
	for _, repo := range repos {
		if repo.WorktreePath == "" {
			continue
		}
		worktree := repo.Dir(root)
		rel, inside := sessionpaths.Within(src, worktree)
		if !inside || rel == "." {
			continue
		}
		dir := filepath.Join(sessionpaths.SrcDirName, rel, sessionpaths.ThoughtsDirName)
		documents := documentsUnder(root, dir, "", scan, func(path string) string {
			return strings.TrimPrefix(path, dir+"/")
		})
		if len(documents) == 0 {
			continue
		}
		sort.Slice(documents, func(i, j int) bool { return documents[i].Name < documents[j].Name })
		out = append(out, RepositoryDocuments{Name: repo.Name, Documents: documents})
	}
	return out
}

func documentsUnder(home, dir, prefix string, scan *titleScan, name func(string) string) []Document {
	out := []Document{}
	root, err := os.OpenRoot(home)
	if err != nil {
		return out
	}
	defer root.Close()
	if info, err := root.Lstat(dir); err != nil || !info.IsDir() {
		return out
	}
	_ = fs.WalkDir(root.FS(), dir, func(path string, entry fs.DirEntry, err error) error {
		if err != nil {
			return nil
		}
		if path != dir && ignoredName(entry.Name()) {
			return skipEntry(entry)
		}
		if entry.IsDir() || !markdown.IsFilename(entry.Name()) {
			return nil
		}
		info, err := entry.Info()
		if err != nil || !info.Mode().IsRegular() {
			return nil
		}
		rel := filepath.Join(prefix, path)
		var title string
		kind, id := DocumentKind(rel), ArtifactID(rel)
		if scan != nil {
			var deck bool
			title, deck = scan.title(root, path, rel, info)
			if deck && kind == KindNote {
				kind = KindSlides
			}
			if title == "" {
				title = untitled
				if id == "" {
					title = strings.TrimSuffix(entry.Name(), filepath.Ext(entry.Name()))
				}
			}
		}
		out = append(out, Document{
			Name: name(path), Title: title, Path: rel, Kind: kind, ID: id,
			At: info.ModTime(),
		})
		return nil
	})
	return out
}

// KindFiling is the directory a kind is filed under and the letter its
// filenames open with, for a kind label in any case.
func KindFiling(kind string) (dir, letter string, ok bool) {
	for _, k := range kinds.All() {
		if strings.EqualFold(k.Name, kind) {
			return k.Dir, strings.ToUpper(k.Letter), true
		}
	}
	return "", "", false
}

var kindByDir, kindByLetter, artifactPrefix = indexArtifacts()

func indexArtifacts() (map[string]string, map[string]string, *regexp.Regexp) {
	all := kinds.All()
	dirs := make(map[string]string, len(all))
	letters := make(map[string]string, len(all))
	class := strings.Builder{}
	for _, k := range all {
		label := k.Label()
		dirs[k.Dir] = label
		letters[k.Letter] = label
		class.WriteString(k.Letter)
	}
	return dirs, letters, regexp.MustCompile(`(?i)^(([` + class.String() + `])\d+)[-_.]`)
}

// DocumentKind reads the shared artifact taxonomy first and the workflow's
// filename prefix second. Anything outside both, or kept with the assets, is a note.
func DocumentKind(path string) string {
	if amongAssets(path) {
		return KindNote
	}
	for _, part := range strings.Split(strings.ToLower(filepath.ToSlash(path)), "/") {
		if kind, ok := kindByDir[part]; ok {
			return kind
		}
	}
	match := artifactPrefix.FindStringSubmatch(filepath.Base(path))
	if match == nil {
		return KindNote
	}
	return kindByLetter[strings.ToLower(match[2])]
}

// ArtifactID is the numbered prefix a workflow artifact's filename opens with,
// uppercased, and empty for an asset or a filename that opens with anything else.
func ArtifactID(path string) string {
	if amongAssets(path) {
		return ""
	}
	match := artifactPrefix.FindStringSubmatch(filepath.Base(path))
	if match == nil {
		return ""
	}
	return strings.ToUpper(match[1])
}

// amongAssets reports a path in an assets folder, whose subfolders are named
// freely and so say nothing about the kind of a file in them.
func amongAssets(path string) bool {
	return strings.Contains("/"+filepath.ToSlash(path)+"/", "/"+sessionpaths.AssetsFolder+"/")
}

// ignoredName is a dot-prefixed name or a copy a sync tool made, which the
// thoughts index skips as well.
func ignoredName(name string) bool {
	return strings.HasPrefix(name, ".") || sessionpaths.SyncCopy(name)
}

func skipEntry(entry fs.DirEntry) error {
	if entry.IsDir() {
		return fs.SkipDir
	}
	return nil
}
