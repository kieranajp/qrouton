package session

// The manifest is the polled on-disk session contract shared by all processes.

import (
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"time"

	"github.com/kieranajp/qrouton/internal/atomicfile"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

const manifestSchemaVersion = 2

type RepoRole string

const (
	RepoRoleEditing   RepoRole = "editing"
	RepoRoleReference RepoRole = "reference"
)

// Effective reads an unset role as editing. Assembly always names a role, so an
// empty one means a hand-edited manifest and editing is the safe reading.
func (r RepoRole) Effective() RepoRole {
	if r == "" {
		return RepoRoleEditing
	}
	return r
}

func (r RepoRole) IsEditing() bool { return r.Effective() == RepoRoleEditing }

// Sticker is the id of one of the user's configured stickers. An id the list no
// longer holds reads as no sticker.
type Sticker string

// Next walks order: none or an unlisted id gives the first entry, and the last gives none.
func (s Sticker) Next(order []Sticker) Sticker {
	i := slices.Index(order, s)
	if i+1 >= len(order) {
		if i < 0 && len(order) > 0 {
			return order[0]
		}
		return ""
	}
	return order[i+1]
}

// SessionMode selects the system prompt (and opening message) the runner starts
// under. RPI is the default orchestrated Research→Plan→Implement workflow;
// Assistant is a lighter, open-ended coding session that can escalate to RPI
// on request. Both modes stamp the same prompts, skills, and MCP tools.
type SessionMode string

const (
	ModeRPI       SessionMode = "rpi"
	ModeAssistant SessionMode = "assistant"
)

// StartVia names the endpoint that started a session.
type StartVia string

const (
	StartViaBrowser StartVia = "browser"
	StartViaAPI     StartVia = "api"
)

// StartRecord marks a session a client started with no form. Origin is the
// browser page's, and empty when the request sent none. Tag is the caller's
// own label, never interpreted.
type StartRecord struct {
	Via    StartVia `json:"via"`
	Origin string   `json:"origin"`
	Path   string   `json:"path"`
	Commit string   `json:"commit"`
	Tag    string   `json:"tag,omitempty"`
}

// effective treats an unset or unknown mode as RPI, keeping manifests written
// before the field existed on the default workflow.
func (m SessionMode) effective() SessionMode {
	if m == ModeAssistant {
		return ModeAssistant
	}
	return ModeRPI
}

// ParseMode is how a new session names its mode. Only a manifest from before the
// field existed may leave it unset; a caller that means one says which.
func ParseMode(s string) (SessionMode, error) {
	switch mode := SessionMode(s); mode {
	case ModeRPI, ModeAssistant:
		return mode, nil
	}
	return "", fmt.Errorf("%w %q", ErrInvalidMode, s)
}

// RepoSelection pairs repository metadata with its role in a session. Base
// names the branch the session's work is cut from; empty means the
// repository's default branch.
type RepoSelection struct {
	Repo github.Repo
	Role RepoRole
	Base string
}

type ProgressStep string
type ProgressStatus string

const (
	ProgressMirror   ProgressStep = "mirror"
	ProgressWorktree ProgressStep = "worktree"
	ProgressScaffold ProgressStep = "scaffold"
	ProgressManifest ProgressStep = "manifest"

	ProgressStarted   ProgressStatus = "started"
	ProgressCompleted ProgressStatus = "completed"
	ProgressFailed    ProgressStatus = "failed"

	// ProgressAdvanced is an update within a step that is still running — git's
	// own clone and fetch progress. Consumers that only report outcomes ignore
	// it; the assembly screen draws it as a bar.
	ProgressAdvanced ProgressStatus = "advanced"
)

type Progress struct {
	Step   ProgressStep
	Status ProgressStatus
	Repo   *github.Repo
	Role   RepoRole
	Err    error

	// Phase and Percent carry git's own reckoning on a ProgressAdvanced event,
	// e.g. "Receiving objects" at 47.
	Phase   string
	Percent int
}

type ProgressFunc func(Progress)

type Manifest struct {
	SchemaVersion int         `json:"schemaVersion"`
	Name          string      `json:"name"`
	Slug          string      `json:"slug"`
	Description   string      `json:"description"`
	TicketURL     string      `json:"ticketUrl,omitempty"`
	Mode          SessionMode `json:"mode,omitempty"`
	Sticker       Sticker     `json:"sticker,omitempty"`
	// Runner is the coding agent this session was assembled with, so every later
	// boot starts the one that was chosen rather than the workbench's default.
	Runner     string             `json:"runner,omitempty"`
	Profile    string             `json:"profile,omitempty"` // empty launches on the runner's default profile
	Start      *StartRecord       `json:"start,omitempty"`
	CreatedAt  time.Time          `json:"createdAt"`
	Repos      []ManifestRepo     `json:"repos"`
	Escalation *EscalationOutcome `json:"escalation,omitempty"`
	// ThoughtsRoot is the id of the root chosen at creation; the thoughts link
	// wins when the two disagree.
	ThoughtsRoot string  `json:"thoughtsRoot,omitempty"`
	Summary      Summary `json:"summary,omitzero"`
	Digest       Digest  `json:"digest,omitzero"`
}

// Summary is the orchestrator's own line on what the session is building.
// Stage is empty when it was written before the session had repositories.
type Summary struct {
	Text  string    `json:"text"`
	Stage string    `json:"stage,omitempty"`
	At    time.Time `json:"at"`
}

// Digest is the orchestrator's prose on where the session stands, replaced whole
// on every write.
type Digest struct {
	Text string    `json:"text"`
	At   time.Time `json:"at"`
}

// EscalationStatus is how a picker-driven escalation attempt ended.
type EscalationStatus string

const (
	EscalationConfirmed EscalationStatus = "confirmed"
	EscalationCancelled EscalationStatus = "cancelled"
)

// EscalationOutcome records the most recent escalation attempt. The picker
// writes it as part of its single atomic manifest write; the escalate MCP tool
// polls At to notice an outcome newer than the picker it spawned.
type EscalationOutcome struct {
	Status EscalationStatus `json:"status"`
	At     time.Time        `json:"at"`
}

// EffectiveMode is the session's runner mode, defaulting to RPI for manifests
// written before the field existed.
func (m Manifest) EffectiveMode() SessionMode { return m.Mode.effective() }

// DisplayName is what a session is called: its Name, or its Slug for one written
// before it had a name.
func (m Manifest) DisplayName() string {
	if m.Name != "" {
		return m.Name
	}
	return m.Slug
}

// Branch is the session branch: the first editing repo's branch.
func (m Manifest) Branch() string {
	for _, r := range m.Repos {
		if r.Branch != "" {
			return r.Branch
		}
	}
	return ""
}

type ManifestRepo struct {
	Name          string   `json:"name"`
	Org           string   `json:"org"`
	Role          RepoRole `json:"role,omitempty"`
	Branch        string   `json:"branch,omitempty"`
	DefaultBranch string   `json:"defaultBranch,omitempty"`
	// BaseBranch is the branch this repository was cut from when it is not the
	// default one. Absent reads as the default branch, which is what every
	// manifest written before the picker offered a choice says.
	BaseBranch   string `json:"baseBranch,omitempty"`
	Revision     string `json:"revision,omitempty"`
	WorktreePath string `json:"worktreePath"`
	SSHURL       string `json:"sshUrl,omitempty"` // clone URL for mirror re-creation on resume
}

// ID is the repository's GitHub org/name.
func (r ManifestRepo) ID() string { return r.Org + repoIDSeparator + r.Name }

// Dir is the repository's checkout under the session root.
func (r ManifestRepo) Dir(root string) string {
	return filepath.Join(root, r.WorktreePath)
}

// BaseRef addresses the branch this repository's work is cut from, as the
// mirror sees it, or is empty when the manifest names no branch at all.
func (r ManifestRepo) BaseRef() string {
	switch {
	case r.BaseBranch != "":
		return remoteRefPrefix + r.BaseBranch
	case r.DefaultBranch != "":
		return remoteRefPrefix + r.DefaultBranch
	}
	return ""
}

// inSrc holds a checkout to the session's src directory. The agent can write
// the manifest, and removing a session removes every checkout it names.
func (r ManifestRepo) inSrc() bool {
	if r.WorktreePath == "" {
		return true
	}
	rel, inside := sessionpaths.Within(sessionpaths.SrcDirName, r.WorktreePath)
	return inside && rel != "."
}

// Scan: a session is any direct child of root containing a qrouton.json.
func Scan(root string) ([]Manifest, error) {
	entries, err := os.ReadDir(root)
	if os.IsNotExist(err) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	var out []Manifest
	for _, e := range entries {
		if !e.IsDir() {
			continue
		}
		b, err := atomicfile.Read(sessionpaths.Manifest(filepath.Join(root, e.Name())))
		if err != nil {
			continue
		}
		if m, err := decode(b); err == nil {
			out = append(out, m)
		}
	}
	return out, nil
}

// decode is the one reader of the on-disk document, so a manifest a session
// cannot be resumed from never appears in a listing either.
func decode(b []byte) (Manifest, error) {
	var m Manifest
	if err := json.Unmarshal(b, &m); err != nil {
		return Manifest{}, err
	}
	if err := m.validate(); err != nil {
		return Manifest{}, err
	}
	return m, nil
}

func (m Manifest) validate() error {
	for _, r := range m.Repos {
		if role := r.Role.Effective(); role != RepoRoleEditing && role != RepoRoleReference {
			return invalidRole(r.Role, r.Org, r.Name)
		}
		if !r.inSrc() {
			return outsideSrc(r.WorktreePath, r.Org, r.Name)
		}
	}
	return nil
}

// SetMode rewrites the manifest's mode — escalation writes rpi, de-escalation
// assistant — so the next launch stamps the new prompt instead of reverting.
func SetMode(dir string, mode SessionMode) error {
	return UpdateManifest(dir, func(m Manifest) (Manifest, error) {
		m.Mode = mode.effective()
		return m, nil
	})
}

// Load reads one session directory's manifest.
func Load(dir string) (Manifest, error) {
	b, err := atomicfile.Read(sessionpaths.Manifest(dir))
	if err != nil {
		return Manifest{}, err
	}
	return decode(b)
}

// UpdateManifest applies mutate to a session's manifest under a lock the other
// writing processes take too, so a load, an edit and the replace that follows
// it are one step rather than three a concurrent writer can interleave with.
func UpdateManifest(dir string, mutate func(Manifest) (Manifest, error)) error {
	return withManifestLock(dir, func() error {
		prev, err := Load(dir)
		if err != nil {
			return err
		}
		m, err := mutate(prev)
		if err != nil {
			return err
		}
		return writeManifest(dir, prev, m)
	})
}

// WriteManifest replaces a session's manifest with one composed from nothing on
// disk. Changing a manifest that already exists goes through UpdateManifest.
func WriteManifest(dir string, m Manifest) error {
	prev, _ := Load(dir)
	return writeManifest(dir, prev, m)
}

func writeManifest(dir string, prev, m Manifest) error {
	b, err := json.MarshalIndent(m, "", "  ")
	if err != nil {
		return err
	}
	if err := atomicfile.Replace(sessionpaths.Manifest(dir), b, fileMode); err != nil {
		return err
	}
	if escalatesToRPI(prev, m) {
		// The session-private directory need not exist yet: a manifest can be
		// written before the launcher stages anything. Best-effort beyond that —
		// losing the marker costs the fresh context, not the escalation itself.
		_ = os.MkdirAll(sessionpaths.Dir(dir), dirMode)
		_ = os.WriteFile(sessionpaths.HandoffPending(dir), nil, fileMode)
	}
	return nil
}

// withManifestLock serialises a read-modify-write against the desktop, the mode
// verb and assembly, which are separate processes editing the same file.
func withManifestLock(dir string, fn func() error) error {
	if err := os.MkdirAll(sessionpaths.Dir(dir), dirMode); err != nil {
		return err
	}
	return atomicfile.WithLock(sessionpaths.ManifestLock(dir), fileMode, fn)
}

// escalatesToRPI reports whether replacing prev with m turns an assistant
// session into an RPI one. That transition alone hands the next runner a fresh
// conversation, so it is marked here — the one place every mode change passes
// through, rather than in each caller that happens to set a mode.
func escalatesToRPI(prev, m Manifest) bool {
	return prev.Mode.effective() == ModeAssistant && m.Mode.effective() == ModeRPI
}
