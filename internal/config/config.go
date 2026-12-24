package config

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"sync"
	"syscall"

	"github.com/kieranajp/qrouton/internal/atomicfile"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/theme"
	"github.com/kieranajp/qrouton/internal/vault"
)

type Config struct {
	mu      *sync.RWMutex
	writeMu *sync.Mutex

	Orgs []string `json:"orgs"` // GitHub orgs for the repo picker
	Root string   `json:"root"` // sessions live flat under it; mirrors under <root>/.mirrors

	// Keyed by runner id rather than a bare argv list: with the runner buried in
	// argv[0], an override that dropped a flag looked like one that merely named
	// a runner.
	Launch map[string][]string `json:"launch,omitempty"`

	// A runner's default profile is never listed.
	Profiles map[string][]RunnerProfile `json:"profiles,omitempty"`

	Editor []string `json:"editor,omitempty"`

	// ThoughtsPlacement is the fingerprint of the thoughts folders the last
	// automatic placement check ran against. A different fingerprint at launch
	// runs the check again.
	ThoughtsPlacement string `json:"thoughtsPlacement,omitempty"`

	// ThoughtsPlacementChecked is read only to migrate a config written before
	// the fingerprint existed. Only the placement check's own save clears it.
	ThoughtsPlacementChecked bool `json:"thoughtsPlacementChecked,omitempty"`

	// Stamped on new artefacts. Absent falls back to git's user.name, then the login name.
	Author string `json:"author,omitempty"`

	// Absent reads false, so a hand-written config sees the first-run flow once.
	Welcomed bool `json:"welcomed,omitempty"`

	// Absent reads false, so the chime stays on until someone turns it off.
	Quiet bool `json:"quiet,omitempty"`

	// Absent derives today's four stickers; an empty list means no stickers.
	Stickers *[]Sticker `json:"stickers,omitempty"`

	// Read only to derive Stickers from a config written before the list existed.
	StickerLabels *StickerLabels `json:"stickerLabels,omitempty"`

	Thoughts Thoughts `json:"thoughts,omitzero"`

	// A whole percent. Absent reads as 100.
	UIScale int `json:"uiScale,omitempty"`

	BrowserStart BrowserStart `json:"browserStart,omitzero"`

	warnings []string
}

// BrowserStart lets a page on this machine start sessions. It is off until
// Origins names at least one page origin.
type BrowserStart struct {
	Origins []string `json:"origins,omitempty"`
	Port    int      `json:"port,omitempty"`
	Runner  string   `json:"runner,omitempty"`
	Profile string   `json:"profile,omitempty"`
	Mode    string   `json:"mode,omitempty"`
}

func (b BrowserStart) Enabled() bool { return len(b.Origins) > 0 }

func (b BrowserStart) EffectivePort() int {
	if b.Port == 0 {
		return BrowserStartDefaultPort
	}
	return b.Port
}

func (b BrowserStart) EffectiveMode() string {
	if b.Mode == "" {
		return BrowserStartDefaultMode
	}
	return b.Mode
}

// Warnings lists the non-fatal problems Load found. They describe that load, so
// a Snapshot does not carry them.
func (c *Config) Warnings() []string { return slices.Clone(c.warnings) }

// Thoughts names where sessions write their documents. Default is private.
type Thoughts struct {
	Default string         `json:"default,omitempty"`
	Roots   []ThoughtsRoot `json:"roots,omitempty"`
}

// RunnerProfile is one account a runner launches on, kept in its own folder.
type RunnerProfile struct {
	ID    string `json:"id"`
	Label string `json:"label"`
	Dir   string `json:"dir"`
}

type ThoughtsRoot struct {
	ID   string   `json:"id"`
	Path string   `json:"path"`
	Orgs []string `json:"orgs,omitempty"`
}

// Sticker is one entry in the user's sticker list. List order is rail cycle order.
type Sticker struct {
	ID     string `json:"id"`
	Colour string `json:"colour"`
	Symbol string `json:"symbol"`
	Label  string `json:"label"`
}

type StickerLabels struct {
	Star        string `json:"star"`
	Bookmark    string `json:"bookmark"`
	Question    string `json:"question"`
	Exclamation string `json:"exclamation"`
}

var DefaultStickerLabels = StickerLabels{
	Star:        "Important",
	Bookmark:    "Read later",
	Question:    "Needs follow-up",
	Exclamation: "Has bugs",
}

var zeroConfigMutex sync.RWMutex
var zeroConfigWriteMutex sync.Mutex

func (c *Config) mutex() *sync.RWMutex {
	if c.mu != nil {
		return c.mu
	}
	return &zeroConfigMutex
}

func (c *Config) writeMutex() *sync.Mutex {
	if c.writeMu != nil {
		return c.writeMu
	}
	return &zeroConfigWriteMutex
}

// Transact holds the config writer boundary while fn works from one snapshot.
func (c *Config) Transact(fn func(*Config) error) error {
	c.writeMutex().Lock()
	defer c.writeMutex().Unlock()
	return fn(c.Snapshot())
}

// Snapshot answers an independent generation of the complete config.
func (c *Config) Snapshot() *Config {
	if c == nil {
		return nil
	}
	c.mutex().RLock()
	defer c.mutex().RUnlock()
	return clone(c)
}

// Replace publishes every field from next as one live generation.
func (c *Config) Replace(next *Config) {
	replacement := next.Snapshot()
	c.mutex().Lock()
	defer c.mutex().Unlock()
	c.Orgs = replacement.Orgs
	c.Root = replacement.Root
	c.Launch = replacement.Launch
	c.Profiles = replacement.Profiles
	c.Editor = replacement.Editor
	c.Author = replacement.Author
	c.ThoughtsPlacement = replacement.ThoughtsPlacement
	c.ThoughtsPlacementChecked = replacement.ThoughtsPlacementChecked
	c.Welcomed = replacement.Welcomed
	c.Quiet = replacement.Quiet
	c.Stickers = replacement.Stickers
	c.StickerLabels = replacement.StickerLabels
	c.Thoughts = replacement.Thoughts
	c.UIScale = replacement.UIScale
	c.BrowserStart = replacement.BrowserStart
}

func clone(c *Config) *Config {
	out := &Config{
		mu:                       &sync.RWMutex{},
		writeMu:                  &sync.Mutex{},
		Orgs:                     append([]string(nil), c.Orgs...),
		Root:                     c.Root,
		Editor:                   append([]string(nil), c.Editor...),
		Author:                   c.Author,
		ThoughtsPlacement:        c.ThoughtsPlacement,
		ThoughtsPlacementChecked: c.ThoughtsPlacementChecked,
		Welcomed:                 c.Welcomed,
		Quiet:                    c.Quiet,
		UIScale:                  c.UIScale,
	}
	if c.Launch != nil {
		out.Launch = make(map[string][]string, len(c.Launch))
		for runner, argv := range c.Launch {
			out.Launch[runner] = append([]string(nil), argv...)
		}
	}
	if c.Profiles != nil {
		out.Profiles = make(map[string][]RunnerProfile, len(c.Profiles))
		for runner, profiles := range c.Profiles {
			out.Profiles[runner] = slices.Clone(profiles)
		}
	}
	if c.Stickers != nil {
		stickers := slices.Clone(*c.Stickers)
		if stickers == nil {
			stickers = []Sticker{}
		}
		out.Stickers = &stickers
	}
	if c.StickerLabels != nil {
		labels := *c.StickerLabels
		out.StickerLabels = &labels
	}
	out.BrowserStart = c.BrowserStart
	out.BrowserStart.Origins = slices.Clone(c.BrowserStart.Origins)
	out.Thoughts = Thoughts{Default: c.Thoughts.Default}
	for _, r := range c.Thoughts.Roots {
		out.Thoughts.Roots = append(out.Thoughts.Roots, ThoughtsRoot{ID: r.ID, Path: r.Path, Orgs: slices.Clone(r.Orgs)})
	}
	return out
}

// DefaultThoughtsRoot is the thoughts root derived from a sessions root.
func DefaultThoughtsRoot(root string) string {
	return filepath.Join(root, sessionpaths.ThoughtsDirName)
}

// ThoughtsRoots lists the default root first, at <root>/thoughts unless set.
func (c *Config) ThoughtsRoots() []ThoughtsRoot {
	snapshot := c.Snapshot()
	def := snapshot.Thoughts.Default
	if strings.TrimSpace(def) == "" {
		def = DefaultThoughtsRoot(snapshot.Root)
	}
	return append([]ThoughtsRoot{{ID: DefaultThoughtsID, Path: def}}, snapshot.Thoughts.Roots...)
}

// RouteThoughts answers a mapped root only when every org maps to it.
func (c *Config) RouteThoughts(orgs []string) ThoughtsRoot {
	roots := c.ThoughtsRoots()
	routed := -1
	for _, org := range orgs {
		i := slices.IndexFunc(roots, func(r ThoughtsRoot) bool {
			return slices.ContainsFunc(r.Orgs, func(o string) bool { return strings.EqualFold(strings.TrimSpace(o), strings.TrimSpace(org)) })
		})
		if i < 0 || routed >= 0 && i != routed {
			return roots[0]
		}
		routed = i
	}
	return roots[max(routed, 0)]
}

// CheckThoughts runs the validation Save runs, without writing anything.
func CheckThoughts(cfg *Config) error {
	resolved := clone(cfg.Snapshot())
	resolvePaths(resolved)
	roots := resolved.ThoughtsRoots()
	if err := validateThoughts(roots); err != nil {
		return err
	}
	if r, held := holdingRoot(resolved.Root, roots); held {
		return fmt.Errorf("%w: %q", ErrThoughtsHoldsRoot, r.ID)
	}
	return nil
}

func holdingRoot(sessionsRoot string, roots []ThoughtsRoot) (ThoughtsRoot, bool) {
	for _, r := range roots {
		if vault.Contains(r.Path, sessionsRoot) {
			return r, true
		}
	}
	return ThoughtsRoot{}, false
}

func validateThoughts(roots []ThoughtsRoot) error {
	profiles := make([]vault.Profile, len(roots))
	owners := map[string]string{}
	for i, r := range roots {
		if i > 0 && (strings.EqualFold(r.ID, DefaultThoughtsID) || len(r.Orgs) == 0) {
			return fmt.Errorf("%w: %q", ErrThoughtsRoot, r.ID)
		}
		for _, org := range r.Orgs {
			key := strings.ToLower(strings.TrimSpace(org))
			if key == "" {
				return fmt.Errorf("%w: %q", ErrThoughtsRoot, r.ID)
			}
			if owner, ok := owners[key]; ok {
				return fmt.Errorf("%w: %s on %q and %q", ErrThoughtsOrg, org, owner, r.ID)
			}
			owners[key] = r.ID
		}
		profiles[i] = vault.Profile{ID: r.ID, Root: r.Path}
	}
	return vault.Validate(profiles)
}

func (c *Config) Profile(runner, id string) (RunnerProfile, bool) {
	c.mutex().RLock()
	defer c.mutex().RUnlock()
	for _, p := range c.Profiles[runner] {
		if p.ID == id {
			return p, true
		}
	}
	return RunnerProfile{}, false
}

func checkProfiles(profiles map[string][]RunnerProfile) error {
	for runner, list := range profiles {
		seen := map[string]bool{}
		for _, p := range list {
			switch {
			case strings.TrimSpace(p.ID) == "" || strings.TrimSpace(p.Label) == "":
				return fmt.Errorf("%w: %s %q", ErrProfileID, runner, p.ID)
			case seen[p.ID]:
				return fmt.Errorf("%w: %s %q", ErrProfileDuplicate, runner, p.ID)
			case !filepath.IsAbs(p.Dir) || filepath.Clean(p.Dir) != p.Dir:
				return fmt.Errorf("%w: %s %q %q", ErrProfileDir, runner, p.ID, p.Dir)
			}
			seen[p.ID] = true
		}
	}
	return nil
}

// EffectiveStickers answers the sticker list, or the four legacy stickers
// labelled from stickerLabels when config.json has no list yet.
func (c *Config) EffectiveStickers() []Sticker {
	snapshot := c.Snapshot()
	if snapshot == nil {
		snapshot = &Config{}
	}
	if snapshot.Stickers != nil {
		return slices.Clone(*snapshot.Stickers)
	}
	labels := effectiveStickerLabels(snapshot)
	return []Sticker{
		{ID: LegacyStickerStar, Colour: "blue", Symbol: "star", Label: labels.Star},
		{ID: LegacyStickerBookmark, Colour: "green", Symbol: "bookmark", Label: labels.Bookmark},
		{ID: LegacyStickerQuestion, Colour: "orange", Symbol: "question", Label: labels.Question},
		{ID: LegacyStickerExclamation, Colour: "red", Symbol: "exclamation", Label: labels.Exclamation},
	}
}

// CheckSticker refuses a colour or symbol outside the palette.
func CheckSticker(s Sticker) error {
	if !slices.Contains(theme.StickerColours(), s.Colour) {
		return fmt.Errorf("%w: %q", ErrStickerColour, s.Colour)
	}
	if !slices.Contains(stickerSymbols, s.Symbol) {
		return fmt.Errorf("%w: %q", ErrStickerSymbol, s.Symbol)
	}
	return nil
}

func effectiveStickerLabels(c *Config) StickerLabels {
	labels := DefaultStickerLabels
	if c.StickerLabels == nil {
		return labels
	}
	if c.StickerLabels.Star != "" {
		labels.Star = c.StickerLabels.Star
	}
	if c.StickerLabels.Bookmark != "" {
		labels.Bookmark = c.StickerLabels.Bookmark
	}
	if c.StickerLabels.Question != "" {
		labels.Question = c.StickerLabels.Question
	}
	if c.StickerLabels.Exclamation != "" {
		labels.Exclamation = c.StickerLabels.Exclamation
	}
	return labels
}

// UIScaleSteps lists every percent the UI scale may take, smallest first.
func UIScaleSteps() []int {
	var steps []int
	for p := UIScaleMin; p <= UIScaleMax; p += UIScaleStep {
		steps = append(steps, p)
	}
	return steps
}

func ValidUIScale(percent int) bool {
	return percent >= UIScaleMin && percent <= UIScaleMax && (percent-UIScaleMin)%UIScaleStep == 0
}

// EffectiveUIScale answers 100 for an unset or hand-edited off-grid value.
func (c *Config) EffectiveUIScale() int {
	if percent := c.Snapshot().UIScale; ValidUIScale(percent) {
		return percent
	}
	return UIScaleDefault
}

func xdgDir(envVar, fallback string) string {
	base := os.Getenv(envVar)
	if base == "" {
		home, _ := os.UserHomeDir()
		base = filepath.Join(home, fallback)
	}
	return filepath.Join(base, appDirName)
}

func Path() string {
	return filepath.Join(xdgDir(configHomeEnvVar, configHomeFallback), configFileName)
}

func CacheDir() string {
	return xdgDir(cacheHomeEnvVar, cacheHomeFallback)
}

func CachePath() string {
	return filepath.Join(CacheDir(), cacheFileName)
}

func PullsCachePath() string {
	return filepath.Join(CacheDir(), pullsCacheFileName)
}

// WebGLLogPath records the page's WebGL renderers coming and going, under QROUTON_INSPECT.
func WebGLLogPath() string {
	return filepath.Join(CacheDir(), webglLogFileName)
}

// Load reads config.json if it exists, and otherwise starts from defaults —
// deliberately without prompting. A zero-repo session needs neither a root nor
// owners, so nothing may block a launch here, and an empty owner list is simply
// an empty repository list. QROUTON_ROOT / QROUTON_ORGS override at runtime.
func Load() (*Config, error) {
	cfg, err := resolve()
	if err != nil {
		return nil, err
	}
	return cfg, os.MkdirAll(cfg.Root, dirMode)
}

// Check reports what would make Load fail on config.json, and makes nothing.
func Check() error {
	cfg, err := resolve()
	if err != nil {
		return err
	}
	return canMake(cfg.Root)
}

// writeAndSearch is what access(2) calls W_OK and X_OK.
const writeAndSearch = 0x2 | 0x1

// canMake reports what would stop MkdirAll making dir.
func canMake(dir string) error {
	at := dir
	info, err := os.Stat(at)
	for errors.Is(err, os.ErrNotExist) {
		at = filepath.Dir(at)
		info, err = os.Stat(at)
	}
	if err == nil && !info.IsDir() {
		err = &os.PathError{Op: "mkdir", Path: dir, Err: syscall.ENOTDIR}
	}
	if err == nil && at != dir && syscall.Access(at, writeAndSearch) != nil {
		err = &os.PathError{Op: "mkdir", Path: dir, Err: syscall.EACCES}
	}
	return err
}

func resolve() (*Config, error) {
	cfg, err := ReadFile()
	if err != nil {
		return nil, err
	}
	if v := os.Getenv(rootEnvVar); v != "" {
		cfg.Root = v
	}
	if v := os.Getenv(orgsEnvVar); v != "" {
		cfg.Orgs = splitOrgs(v)
	}
	resolvePaths(cfg)
	roots := cfg.ThoughtsRoots()
	if err := validateThoughts(roots); err != nil {
		return nil, fmt.Errorf("%s: %w", Path(), err)
	}
	if err := checkProfiles(cfg.Profiles); err != nil {
		return nil, fmt.Errorf("%s: %w", Path(), err)
	}
	if r, held := holdingRoot(cfg.Root, roots); held {
		cfg.warnings = append(cfg.warnings, fmt.Sprintf("thoughts folder %q (%s) holds the sessions root %q", r.ID, r.Path, cfg.Root))
	}
	return cfg, nil
}

// ReadFile answers config.json as written, without the runtime overrides or
// path expansion Load applies, so a save from it keeps the user's own text.
func ReadFile() (*Config, error) {
	cfg := &Config{mu: &sync.RWMutex{}, writeMu: &sync.Mutex{}}
	b, err := os.ReadFile(Path())
	switch {
	case os.IsNotExist(err):
	case err != nil:
		return nil, err
	default:
		if err := json.Unmarshal(b, cfg); err != nil {
			return nil, fmt.Errorf("%s: %w", Path(), err)
		}
	}
	return cfg, nil
}

func resolvePaths(cfg *Config) {
	if strings.TrimSpace(cfg.Root) == "" {
		cfg.Root = defaultRoot
	}
	cfg.Root = expandHome(cfg.Root)
	cfg.Thoughts.Default = expandHome(cfg.Thoughts.Default)
	for i := range cfg.Thoughts.Roots {
		cfg.Thoughts.Roots[i].Path = expandHome(cfg.Thoughts.Roots[i].Path)
	}
	for _, profiles := range cfg.Profiles {
		for i := range profiles {
			profiles[i].Dir = expandHome(profiles[i].Dir)
		}
	}
}

func Save(cfg *Config) error {
	snapshot := cfg.Snapshot()
	if err := CheckThoughts(snapshot); err != nil {
		return err
	}
	resolved := clone(snapshot)
	resolvePaths(resolved)
	if err := checkProfiles(resolved.Profiles); err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(Path()), dirMode); err != nil {
		return err
	}
	b, err := json.MarshalIndent(snapshot, "", "  ")
	if err != nil {
		return err
	}
	return atomicfile.Replace(Path(), b, fileMode)
}

func RootOverridden() bool { return os.Getenv(rootEnvVar) != "" }

func OrgsOverridden() bool { return os.Getenv(orgsEnvVar) != "" }

// DefaultRoot is the root an empty config.json resolves to, before ~ expansion.
func DefaultRoot() string { return defaultRoot }

// WithoutOverrides drops the runtime overrides from an environment, so a process
// inheriting it reads the config file's answer rather than this one's.
// EnvVars names the variables that decide which config.json, cache and
// overrides a process reads.
func EnvVars() []string {
	return []string{homeDirEnvVar, configHomeEnvVar, cacheHomeEnvVar, rootEnvVar, orgsEnvVar}
}

func WithoutOverrides(env []string) []string {
	out := make([]string, 0, len(env))
	for _, entry := range env {
		name, _, _ := strings.Cut(entry, envAssign)
		if name == rootEnvVar || name == orgsEnvVar {
			continue
		}
		out = append(out, entry)
	}
	return out
}

func splitOrgs(s string) []string { return NormaliseOrgs(strings.Split(s, orgSeparator)) }

// NormaliseOrgs trims each org and drops blanks and repeats, keeping order.
func NormaliseOrgs(orgs []string) []string {
	var out []string
	seen := make(map[string]bool)
	for _, org := range orgs {
		org = strings.TrimSpace(org)
		if org != "" && !seen[org] {
			seen[org] = true
			out = append(out, org)
		}
	}
	return out
}

// ExpandHome resolves a leading ~ against the user's home directory, the same
// expansion Load applies to a configured root.
func ExpandHome(p string) string { return expandHome(p) }

func expandHome(p string) string {
	if strings.HasPrefix(p, homeSlash) || p == homePrefix {
		home, _ := os.UserHomeDir()
		return filepath.Join(home, strings.TrimPrefix(p, homePrefix))
	}
	return p
}
