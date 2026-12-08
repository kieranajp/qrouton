package config

import (
	"errors"
	"os"
	"path/filepath"
	"reflect"
	"slices"
	"strings"
	"testing"

	"github.com/kieranajp/qrouton/internal/vault"
)

func TestSplitOrgsTrimsDeduplicatesAndDropsEmptyValues(t *testing.T) {
	got := splitOrgs(" lifesum, second-org, lifesum, ,third ")
	want := []string{"lifesum", "second-org", "third"}
	if !reflect.DeepEqual(got, want) {
		t.Fatalf("splitOrgs() = %#v, want %#v", got, want)
	}
}

// A zero-repo session needs neither a configured root nor GitHub owners, so
// Load must succeed with no config file at all and without prompting. If this
// regresses, `qrouton <dir>` stops being a no-configuration entry point.
func TestLoadWithoutConfigFileDefaultsInsteadOfPrompting(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	root := t.TempDir()
	t.Setenv("QROUTON_ROOT", root)

	cfg, err := Load()
	if err != nil {
		t.Fatal("Load failed with no config file:", err)
	}
	if len(cfg.Orgs) != 0 {
		t.Fatalf("orgs invented from nowhere: %#v", cfg.Orgs)
	}
	if cfg.Root != root {
		t.Fatalf("root = %q, want %q", cfg.Root, root)
	}
	if cfg.Welcomed {
		t.Fatal("a config nobody has written claims first run has been through")
	}
	if _, err := os.Stat(Path()); !os.IsNotExist(err) {
		t.Fatal("Load wrote a config file; nothing was configured yet")
	}
}

// A hand-written config predating the marker sees the first-run flow once.
func TestLoadReadsAConfigWithoutTheWelcomedMarkerAsNotWelcomed(t *testing.T) {
	configHome := t.TempDir()
	t.Setenv("XDG_CONFIG_HOME", configHome)
	t.Setenv("QROUTON_ROOT", t.TempDir())
	dir := filepath.Join(configHome, appDirName)
	if err := os.MkdirAll(dir, dirMode); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, configFileName),
		[]byte(`{"orgs":["acme"],"root":"unused"}`), fileMode); err != nil {
		t.Fatal(err)
	}

	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if cfg.Welcomed {
		t.Fatal("a config with no welcomed key reads as welcomed")
	}
}

func TestSaveWritesTheWelcomedMarkerAndOmitsItWhenUnset(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("XDG_CONFIG_HOME", dir)

	if err := Save(&Config{Root: "/sessions", Welcomed: true}); err != nil {
		t.Fatal(err)
	}
	b, err := os.ReadFile(Path())
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(b), `"welcomed": true`) {
		t.Fatalf("saved config carries no welcomed marker: %s", b)
	}

	if err := Save(&Config{Root: "/sessions"}); err != nil {
		t.Fatal(err)
	}
	b, err = os.ReadFile(Path())
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(b), `"welcomed"`) {
		t.Fatalf("saved config claims a marker nobody set: %s", b)
	}
}

// With no root anywhere, sessions still get somewhere to live.
func TestLoadDefaultsRootWhenUnset(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("HOME", t.TempDir())
	t.Setenv("QROUTON_ROOT", "")

	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if cfg.Root == "" || cfg.Root == defaultRoot {
		t.Fatalf("root not resolved to an absolute default: %q", cfg.Root)
	}
	if _, err := os.Stat(cfg.Root); err != nil {
		t.Fatal("default root not created:", err)
	}
}

func TestLoadReadsLaunchOverridesVerbatim(t *testing.T) {
	configHome := t.TempDir()
	t.Setenv("XDG_CONFIG_HOME", configHome)
	t.Setenv("QROUTON_ROOT", t.TempDir())
	dir := filepath.Join(configHome, "qrouton")
	os.MkdirAll(dir, 0o755)
	os.WriteFile(filepath.Join(dir, "config.json"),
		[]byte(`{"orgs":["acme"],"root":"unused","launch":{"claude":["claude","--verbose"]}}`), 0o644)

	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	want := map[string][]string{"claude": {"claude", "--verbose"}}
	if !reflect.DeepEqual(cfg.Launch, want) {
		t.Fatalf("launch = %#v, want %#v", cfg.Launch, want)
	}
}

func TestLegacyWindowsPreferenceIsIgnoredAndOmittedOnSave(t *testing.T) {
	dir := t.TempDir()
	t.Setenv("XDG_CONFIG_HOME", dir)
	t.Setenv("QROUTON_ROOT", filepath.Join(dir, "sessions"))
	configDir := filepath.Join(dir, appDirName)
	if err := os.MkdirAll(configDir, 0o755); err != nil {
		t.Fatal(err)
	}
	legacy := `{"orgs":["acme"],"root":"unused","windows":"float","editor":["vi"]}`
	if err := os.WriteFile(filepath.Join(configDir, configFileName), []byte(legacy), 0o644); err != nil {
		t.Fatal(err)
	}

	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if !reflect.DeepEqual(cfg.Orgs, []string{"acme"}) || !reflect.DeepEqual(cfg.Editor, []string{"vi"}) {
		t.Fatalf("legacy config lost ordinary fields: %+v", cfg)
	}
	if err := Save(cfg); err != nil {
		t.Fatal(err)
	}
	saved, err := os.ReadFile(filepath.Join(configDir, configFileName))
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(saved), `"windows"`) {
		t.Fatalf("saved config retained the retired preference: %s", saved)
	}
}

// A successor inheriting an override would have the answer just written to
// config.json overridden the moment it read it.
func TestWithoutOverridesDropsOnlyTheRuntimeOverrides(t *testing.T) {
	env := []string{"PATH=/usr/bin", rootEnvVar + "=/old/sessions", "HOME=/home/me",
		orgsEnvVar + "=acme,other", "QROUTON_ROOTLESS=keep"}
	want := []string{"PATH=/usr/bin", "HOME=/home/me", "QROUTON_ROOTLESS=keep"}
	if got := WithoutOverrides(env); !reflect.DeepEqual(got, want) {
		t.Fatalf("WithoutOverrides() = %#v, want %#v", got, want)
	}

	plain := []string{"PATH=/usr/bin", "HOME=/home/me"}
	if got := WithoutOverrides(plain); !reflect.DeepEqual(got, plain) {
		t.Fatalf("WithoutOverrides() = %#v, want it unchanged", got)
	}
}

func TestExpandHomeResolvesTildeAndLeavesAnAbsolutePathAlone(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)

	if got, want := ExpandHome("~"), home; got != want {
		t.Fatalf("ExpandHome(%q) = %q, want %q", "~", got, want)
	}
	if got, want := ExpandHome("~/work"), filepath.Join(home, "work"); got != want {
		t.Fatalf("ExpandHome(%q) = %q, want %q", "~/work", got, want)
	}
	if got, want := ExpandHome("/srv/sessions"), "/srv/sessions"; got != want {
		t.Fatalf("ExpandHome(%q) = %q, want %q", "/srv/sessions", got, want)
	}
}

func TestEffectiveStickersDeriveTheLegacyFourFromLabelsOrDefaults(t *testing.T) {
	want := []Sticker{
		{ID: "star", Colour: "blue", Symbol: "star", Label: "Important"},
		{ID: "bookmark", Colour: "green", Symbol: "bookmark", Label: "Read later"},
		{ID: "question", Colour: "orange", Symbol: "question", Label: "Needs follow-up"},
		{ID: "exclamation", Colour: "red", Symbol: "exclamation", Label: "Has bugs"},
	}
	if got := (&Config{}).EffectiveStickers(); !reflect.DeepEqual(got, want) {
		t.Fatalf("no config = %#v", got)
	}
	partial := Config{StickerLabels: &StickerLabels{Star: "Pin this", Question: "Ask someone"}}
	want[0].Label, want[2].Label = "Pin this", "Ask someone"
	if got := partial.EffectiveStickers(); !reflect.DeepEqual(got, want) {
		t.Fatalf("from labels = %#v", got)
	}
	listed := []Sticker{{ID: "a1b2c3d4", Colour: "pink", Symbol: "heart", Label: "Ship it"}}
	withList := Config{Stickers: &listed, StickerLabels: &StickerLabels{Star: "ignored"}}
	if got := withList.EffectiveStickers(); !reflect.DeepEqual(got, listed) {
		t.Fatalf("listed = %#v", got)
	}
}

func TestAnEmptyStickerListSurvivesASaveAndReload(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	t.Setenv("QROUTON_ROOT", t.TempDir())
	empty := []Sticker{}
	if err := Save(&Config{Root: "/unused", Stickers: &empty}); err != nil {
		t.Fatal(err)
	}
	b, err := os.ReadFile(Path())
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(b), `"stickers": []`) {
		t.Fatalf("saved config lost the empty list: %s", b)
	}
	loaded, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if got := loaded.EffectiveStickers(); len(got) != 0 {
		t.Fatalf("reloaded stickers = %#v, want none", got)
	}
}

func TestCheckStickerRefusesValuesOutsideThePalette(t *testing.T) {
	if err := CheckSticker(Sticker{Colour: "teal", Symbol: "check"}); err != nil {
		t.Fatal(err)
	}
	if err := CheckSticker(Sticker{Colour: "beige", Symbol: "star"}); !errors.Is(err, ErrStickerColour) {
		t.Fatalf("unknown colour = %v", err)
	}
	if err := CheckSticker(Sticker{Colour: "blue", Symbol: "moon"}); !errors.Is(err, ErrStickerSymbol) {
		t.Fatalf("unknown symbol = %v", err)
	}
}

func TestSnapshotAndReplaceOwnNestedValues(t *testing.T) {
	labels := StickerLabels{Star: "one", Bookmark: "two", Question: "three", Exclamation: "four"}
	stickers := []Sticker{{ID: "one", Colour: "blue", Symbol: "star", Label: "one"}}
	cfg := &Config{
		Orgs: []string{"acme"}, Launch: map[string][]string{"codex": {"codex", "--search"}},
		Editor: []string{"code", "--wait"}, StickerLabels: &labels, Stickers: &stickers,
	}

	snapshot := cfg.Snapshot()
	cfg.Orgs[0] = "changed"
	cfg.Launch["codex"][0] = "changed"
	cfg.Editor[0] = "changed"
	cfg.StickerLabels.Star = "changed"
	(*cfg.Stickers)[0].Label = "changed"
	if snapshot.Orgs[0] != "acme" || snapshot.Launch["codex"][0] != "codex" ||
		snapshot.Editor[0] != "code" || snapshot.StickerLabels.Star != "one" || (*snapshot.Stickers)[0].Label != "one" {
		t.Fatalf("snapshot shares nested values: %+v", snapshot)
	}

	cfg.Replace(snapshot)
	snapshot.Orgs[0] = "mutated snapshot"
	snapshot.Launch["codex"][0] = "mutated snapshot"
	snapshot.Editor[0] = "mutated snapshot"
	snapshot.StickerLabels.Star = "mutated snapshot"
	(*snapshot.Stickers)[0].Label = "mutated snapshot"
	got := cfg.Snapshot()
	if got.Orgs[0] != "acme" || got.Launch["codex"][0] != "codex" ||
		got.Editor[0] != "code" || got.StickerLabels.Star != "one" || (*got.Stickers)[0].Label != "one" {
		t.Fatalf("replacement shares nested values: %+v", got)
	}
}

func writeConfig(t *testing.T, body string) {
	t.Helper()
	configHome := t.TempDir()
	t.Setenv("XDG_CONFIG_HOME", configHome)
	t.Setenv("QROUTON_ROOT", "")
	dir := filepath.Join(configHome, "qrouton")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "config.json"), []byte(body), 0o644); err != nil {
		t.Fatal(err)
	}
}

func TestLoadDerivesTheDefaultThoughtsRootAndExpandsExtraOnes(t *testing.T) {
	home, root := t.TempDir(), t.TempDir()
	t.Setenv("HOME", home)
	writeConfig(t, `{"root":"`+root+`","thoughts":{"roots":[{"id":"work","path":"~/Sync/work","orgs":["Acme"]}]}}`)
	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	want := []ThoughtsRoot{
		{ID: DefaultThoughtsID, Path: filepath.Join(root, "thoughts")},
		{ID: "work", Path: filepath.Join(home, "Sync/work"), Orgs: []string{"Acme"}},
	}
	if got := cfg.ThoughtsRoots(); !reflect.DeepEqual(got, want) {
		t.Fatalf("roots = %#v, want %#v", got, want)
	}
	cfg.Root = "/elsewhere"
	if got := cfg.ThoughtsRoots()[0].Path; got != "/elsewhere/thoughts" {
		t.Fatalf("default did not follow the root: %s", got)
	}

	snapshot := cfg.Snapshot()
	cfg.Thoughts.Roots[0].Orgs[0] = "changed"
	if snapshot.Thoughts.Roots[0].Orgs[0] != "Acme" {
		t.Fatal("snapshot shares the thoughts roots")
	}
	cfg.Replace(snapshot)
	if err := Save(cfg); err != nil {
		t.Fatal(err)
	}
	saved, err := os.ReadFile(Path())
	if err != nil || !strings.Contains(string(saved), `"orgs": [`) || strings.Contains(string(saved), `"default"`) {
		t.Fatalf("saved config = %s, %v", saved, err)
	}
}

func TestLoadRefusesThoughtsRootsThatCouldMixMaterial(t *testing.T) {
	root := t.TempDir()
	for name, roots := range map[string]string{
		"org on two roots":  `[{"id":"a","path":"/tmp/a","orgs":["acme"]},{"id":"b","path":"/tmp/b","orgs":["ACME"]}]`,
		"nested in default": `[{"id":"a","path":"` + root + `/thoughts/a","orgs":["acme"]}]`,
		"duplicate id":      `[{"id":"a","path":"/tmp/a","orgs":["acme"]},{"id":"a","path":"/tmp/b","orgs":["other"]}]`,
		"reserved id":       `[{"id":"default","path":"/tmp/a","orgs":["acme"]}]`,
		"no orgs":           `[{"id":"a","path":"/tmp/a"}]`,
		"blank org":         `[{"id":"a","path":"/tmp/a","orgs":[" "]}]`,
		"reserved id cased": `[{"id":"Default","path":"/tmp/a","orgs":["acme"]}]`,
	} {
		writeConfig(t, `{"root":"`+root+`","thoughts":{"roots":`+roots+`}}`)
		if _, err := Load(); err == nil {
			t.Errorf("%s: loaded", name)
		}
	}
}

func TestRouteThoughtsNeedsEveryOrgOnOneRoot(t *testing.T) {
	cfg := &Config{Root: "/s", Thoughts: Thoughts{Roots: []ThoughtsRoot{
		{ID: "work", Path: "/w", Orgs: []string{"acme", "acme-labs"}},
		{ID: "club", Path: "/c", Orgs: []string{"club"}},
	}}}
	for _, tc := range []struct {
		orgs []string
		want string
	}{
		{[]string{"acme", "ACME-labs"}, "work"},
		{[]string{"acme", "someone"}, DefaultThoughtsID},
		{[]string{"acme", "club"}, DefaultThoughtsID},
		{[]string{"someone"}, DefaultThoughtsID},
		{nil, DefaultThoughtsID},
	} {
		if got := cfg.RouteThoughts(tc.orgs).ID; got != tc.want {
			t.Errorf("RouteThoughts(%v) = %s, want %s", tc.orgs, got, tc.want)
		}
	}
}

func TestSaveRefusesARootThatWouldSwallowAnExtraThoughtsRoot(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	cfg := &Config{Root: "/old/sessions", Thoughts: Thoughts{Roots: []ThoughtsRoot{
		{ID: "work", Path: "/new/sessions/thoughts/work", Orgs: []string{"acme"}},
	}}}
	if err := Save(cfg); err != nil {
		t.Fatal(err)
	}
	before, _ := os.ReadFile(Path())
	cfg.Root = "/new/sessions"
	if err := Save(cfg); !errors.Is(err, vault.ErrOverlappingRoots) {
		t.Fatalf("save = %v", err)
	}
	if after, _ := os.ReadFile(Path()); string(after) != string(before) {
		t.Fatalf("a refused save replaced the file: %s", after)
	}
}

func TestEffectiveUIScaleAnswersEachStepAndDefaultsTheRest(t *testing.T) {
	want := []int{80, 90, 100, 110, 120, 130, 140, 150}
	if got := UIScaleSteps(); !slices.Equal(got, want) {
		t.Fatalf("steps = %v, want %v", got, want)
	}
	for _, step := range want {
		if got := (&Config{UIScale: step}).EffectiveUIScale(); got != step {
			t.Fatalf("EffectiveUIScale(%d) = %d", step, got)
		}
	}
	for _, off := range []int{0, -10, 70, 85, 105, 160, 1000} {
		if got := (&Config{UIScale: off}).EffectiveUIScale(); got != 100 {
			t.Fatalf("EffectiveUIScale(%d) = %d, want 100", off, got)
		}
	}
}

func TestSnapshotAndReplaceKeepTheUIScale(t *testing.T) {
	cfg := &Config{UIScale: 130}
	if got := cfg.Snapshot().UIScale; got != 130 {
		t.Fatalf("snapshot dropped the scale: %d", got)
	}
	live := &Config{}
	live.Replace(cfg)
	if got := live.Snapshot().UIScale; got != 130 {
		t.Fatalf("replace dropped the scale: %d", got)
	}
}

func TestSaveOmitsAnUnsetUIScale(t *testing.T) {
	writeConfig(t, `{}`)
	for _, tc := range []struct {
		scale int
		want  bool
	}{{0, false}, {150, true}} {
		if err := Save(&Config{Root: t.TempDir(), UIScale: tc.scale}); err != nil {
			t.Fatal(err)
		}
		b, err := os.ReadFile(Path())
		if err != nil {
			t.Fatal(err)
		}
		if got := strings.Contains(string(b), `"uiScale": 150`); got != tc.want {
			t.Fatalf("scale %d wrote %s", tc.scale, b)
		}
		if !tc.want && strings.Contains(string(b), "uiScale") {
			t.Fatalf("an unset scale was written: %s", b)
		}
	}
}

func TestThoughtsRootsMayNotHoldTheSessionsRoot(t *testing.T) {
	parent := t.TempDir()
	root := filepath.Join(parent, "sessions")
	for name, def := range map[string]string{"the root itself": root, "a parent of the root": parent} {
		writeConfig(t, `{"root":"`+root+`","thoughts":{"default":"`+def+`"}}`)
		loaded, err := Load()
		if err != nil {
			t.Errorf("%s: load = %v", name, err)
		} else if w := loaded.Warnings(); len(w) != 1 || !strings.Contains(w[0], def) || !strings.Contains(w[0], root) {
			t.Errorf("%s: warnings = %q", name, w)
		}
		before, _ := os.ReadFile(Path())
		cfg := &Config{Root: root, Thoughts: Thoughts{Default: def}}
		if err := Save(cfg); !errors.Is(err, ErrThoughtsHoldsRoot) {
			t.Errorf("%s: save = %v", name, err)
		}
		if after, _ := os.ReadFile(Path()); string(after) != string(before) {
			t.Errorf("%s: a refused save replaced the file: %s", name, after)
		}
	}
	shared := &Config{Root: root, Thoughts: Thoughts{Default: t.TempDir(), Roots: []ThoughtsRoot{{ID: "work", Path: parent, Orgs: []string{"acme"}}}}}
	if err := CheckThoughts(shared); !errors.Is(err, ErrThoughtsHoldsRoot) {
		t.Errorf("a shared folder holding the root: %v", err)
	}

	writeConfig(t, `{"root":"`+root+`","thoughts":{"default":"`+filepath.Join(root, "thoughts")+`"}}`)
	loaded, err := Load()
	if err != nil {
		t.Fatalf("<root>/thoughts refused: %v", err)
	}
	if w := loaded.Warnings(); len(w) != 0 {
		t.Fatalf("<root>/thoughts warned: %q", w)
	}
}

func TestAuthorSurvivesSnapshotAndReplace(t *testing.T) {
	src := &Config{Root: "/sessions", Author: "Kieran"}
	if got := src.Snapshot().Author; got != "Kieran" {
		t.Fatalf("snapshot author = %q", got)
	}
	dst := &Config{}
	dst.Replace(src)
	if dst.Author != "Kieran" {
		t.Fatalf("replaced author = %q", dst.Author)
	}
}

func TestThoughtsPlacementSurvivesSnapshotAndReplace(t *testing.T) {
	src := &Config{Root: "/sessions", ThoughtsPlacement: "abc", ThoughtsPlacementChecked: true}
	snap := src.Snapshot()
	if snap.ThoughtsPlacement != "abc" || !snap.ThoughtsPlacementChecked {
		t.Fatal("snapshot dropped a placement field")
	}
	dst := &Config{}
	dst.Replace(src)
	if dst.ThoughtsPlacement != "abc" || !dst.ThoughtsPlacementChecked {
		t.Fatal("Replace dropped a placement field")
	}
	dst.Replace(&Config{Root: "/sessions"})
	if dst.ThoughtsPlacement != "" || dst.ThoughtsPlacementChecked {
		t.Fatal("Replace kept stale placement fields")
	}
}

func TestCacheDirFollowsXDGCacheHomeOnEveryPlatform(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	t.Setenv("XDG_CACHE_HOME", "")
	if got, want := CacheDir(), filepath.Join(home, ".cache", "qrouton"); got != want {
		t.Fatalf("CacheDir() = %q, want %q", got, want)
	}
	cache := t.TempDir()
	t.Setenv("XDG_CACHE_HOME", cache)
	if got, want := CacheDir(), filepath.Join(cache, "qrouton"); got != want {
		t.Fatalf("CacheDir() = %q, want %q", got, want)
	}
	if got, want := PullsCachePath(), filepath.Join(cache, "qrouton", "pulls.json"); got != want {
		t.Fatalf("PullsCachePath() = %q, want %q", got, want)
	}
}

func TestLoadRejectsDuplicateProfileIDs(t *testing.T) {
	writeConfig(t, `{"root":"`+t.TempDir()+`","profiles":{"claude":[`+
		`{"id":"work","label":"Work","dir":"/tmp/a"},{"id":"work","label":"Other","dir":"/tmp/b"}]}}`)
	_, err := Load()
	if !errors.Is(err, ErrProfileDuplicate) {
		t.Fatalf("Load = %v, want %v", err, ErrProfileDuplicate)
	}

	writeConfig(t, `{"root":"`+t.TempDir()+`","profiles":{"claude":[{"id":"work","label":"Work","dir":"/tmp/a"}],`+
		`"codex":[{"id":"work","label":"Work","dir":"/tmp/b"}]}}`)
	if _, err := Load(); err != nil {
		t.Fatalf("one id under two runners: %v", err)
	}
}

func TestLoadRejectsRelativeProfileDir(t *testing.T) {
	home := t.TempDir()
	t.Setenv("HOME", home)
	for name, dir := range map[string]string{
		"relative":       "claude-work",
		"dot relative":   "./claude-work",
		"empty":          "",
		"not clean":      "/tmp/x/../claude-work",
		"trailing slash": "/tmp/claude-work/",
	} {
		writeConfig(t, `{"root":"`+t.TempDir()+`","profiles":{"claude":[{"id":"work","label":"Work","dir":"`+dir+`"}]}}`)
		if _, err := Load(); !errors.Is(err, ErrProfileDir) {
			t.Errorf("%s: Load = %v, want %v", name, err, ErrProfileDir)
		}
	}

	writeConfig(t, `{"root":"`+t.TempDir()+`","profiles":{"claude":[{"id":"work","label":"Work","dir":"~/.claude-work"}]}}`)
	cfg, err := Load()
	if err != nil {
		t.Fatal(err)
	}
	if p, _ := cfg.Profile("claude", "work"); p.Dir != filepath.Join(home, ".claude-work") {
		t.Fatalf("~ expanded to %q", p.Dir)
	}
}

func TestSnapshotAndReplaceKeepProfiles(t *testing.T) {
	cfg := &Config{Profiles: map[string][]RunnerProfile{"claude": {{ID: "work", Label: "Work", Dir: "/tmp/work"}}}}
	snapshot := cfg.Snapshot()
	cfg.Profiles["claude"][0].Label = "changed"
	if p, ok := snapshot.Profile("claude", "work"); !ok || p.Label != "Work" {
		t.Fatalf("snapshot profile = %+v, %v", p, ok)
	}

	live := &Config{}
	live.Replace(snapshot)
	snapshot.Profiles["claude"][0].Label = "mutated snapshot"
	if p, ok := live.Profile("claude", "work"); !ok || p.Label != "Work" {
		t.Fatalf("replaced profile = %+v, %v", p, ok)
	}
}

func TestLoadRejectsAProfileWithoutAnIDOrLabel(t *testing.T) {
	for name, profile := range map[string]string{
		"empty id":    `{"id":"","label":"Work","dir":"/tmp/work"}`,
		"blank id":    `{"id":" ","label":"Work","dir":"/tmp/work"}`,
		"empty label": `{"id":"work","label":"","dir":"/tmp/work"}`,
		"blank label": `{"id":"work","label":" ","dir":"/tmp/work"}`,
	} {
		writeConfig(t, `{"root":"`+t.TempDir()+`","profiles":{"claude":[`+profile+`]}}`)
		if _, err := Load(); !errors.Is(err, ErrProfileID) {
			t.Errorf("%s: Load = %v, want %v", name, err, ErrProfileID)
		}
	}
}

func TestSaveRejectsAnInvalidProfile(t *testing.T) {
	writeConfig(t, `{}`)
	t.Setenv("HOME", t.TempDir())
	t.Setenv("QROUTON_ROOT", t.TempDir())
	cfg := &Config{Root: t.TempDir(), Profiles: map[string][]RunnerProfile{
		"claude": {{ID: "work", Label: "Work", Dir: "relative/work"}},
	}}
	if err := Save(cfg); !errors.Is(err, ErrProfileDir) {
		t.Fatalf("Save = %v, want %v", err, ErrProfileDir)
	}
	saved, err := os.ReadFile(Path())
	if err != nil || string(saved) != `{}` {
		t.Fatalf("a refused save rewrote config.json: %s, %v", saved, err)
	}

	cfg.Profiles["claude"][0].Dir = "~/.claude-work"
	if err := Save(cfg); err != nil {
		t.Fatalf("Save with a ~ folder: %v", err)
	}
}

// Catches a browserStart whose origin list a snapshot or a replacement shares,
// so a later edit to one reaches the live config.
func TestSnapshotAndReplaceOwnTheBrowserStartOrigins(t *testing.T) {
	cfg := &Config{BrowserStart: BrowserStart{Origins: []string{"http://localhost:5173"}, Port: 9000, Runner: "claude", Profile: "work", Mode: "rpi"}}
	snapshot := cfg.Snapshot()
	cfg.BrowserStart.Origins[0] = "changed"
	if snapshot.BrowserStart.Origins[0] != "http://localhost:5173" {
		t.Fatalf("snapshot shares the origins: %v", snapshot.BrowserStart.Origins)
	}
	cfg.Replace(snapshot)
	snapshot.BrowserStart.Origins[0] = "mutated snapshot"
	if got := cfg.Snapshot().BrowserStart; got.Origins[0] != "http://localhost:5173" || got.Port != 9000 || got.Runner != "claude" || got.Profile != "work" || got.Mode != "rpi" {
		t.Fatalf("replacement shares or drops the block: %+v", got)
	}
}

// Catches the next field Replace forgets, since it lists fields by hand.
func TestReplaceCarriesEveryExportedField(t *testing.T) {
	src := &Config{}
	fill(reflect.ValueOf(src).Elem(), "config")
	dst := &Config{}
	dst.Replace(src)
	typ := reflect.TypeFor[Config]()
	for i := range typ.NumField() {
		field := typ.Field(i)
		if !field.IsExported() {
			continue
		}
		want, got := reflect.ValueOf(src).Elem().Field(i).Interface(), reflect.ValueOf(dst).Elem().Field(i).Interface()
		if reflect.ValueOf(want).IsZero() || !reflect.DeepEqual(got, want) {
			t.Errorf("Replace carried %s as %#v, want %#v", field.Name, got, want)
		}
	}
}

// fill gives every exported value under v something other than its zero.
func fill(v reflect.Value, path string) {
	switch v.Kind() {
	case reflect.String:
		v.SetString(path)
	case reflect.Int:
		v.SetInt(7)
	case reflect.Bool:
		v.SetBool(true)
	case reflect.Pointer:
		v.Set(reflect.New(v.Type().Elem()))
		fill(v.Elem(), path)
	case reflect.Slice:
		v.Set(reflect.MakeSlice(v.Type(), 1, 1))
		fill(v.Index(0), path+"[0]")
	case reflect.Map:
		v.Set(reflect.MakeMap(v.Type()))
		value := reflect.New(v.Type().Elem()).Elem()
		fill(value, path+"[k]")
		v.SetMapIndex(reflect.ValueOf("k"), value)
	case reflect.Struct:
		for i := range v.NumField() {
			if v.Type().Field(i).IsExported() {
				fill(v.Field(i), path+"."+v.Type().Field(i).Name)
			}
		}
	}
}
