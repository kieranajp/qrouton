package core

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"net/http"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/google/shlex"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/assembly"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/lineartools"
	"github.com/kieranajp/qrouton/internal/randomid"
	"google.golang.org/protobuf/proto"
)

type Settings struct {
	cfg            *config.Config
	events         Events
	validateEditor func([]string) error
	validateLaunch func(map[string][]string) error
	relaunch       func() error
	applyHost      func() error
	quit           func()
	pinnedRoot     string
	wakeChrome     func()
	reconfigure    func(*config.Config) error
	runners        func() ([]assembly.Runner, error)
	checkToken     func(ctx context.Context, token string) (github.TokenCheck, string)
	linear         lineartools.Tools
}

func newSettings(cfg *config.Config, events Events, validateEditor func([]string) error,
	validateLaunch func(map[string][]string) error, linearCommand, linearEnv []string, relaunch func() error,
	quit, wakeChrome func(), reconfigure func(*config.Config) error, runners func() ([]assembly.Runner, error)) *Settings {
	return &Settings{
		pinnedRoot: pinnedFileRoot(),
		relaunch:   relaunch,
		runners:    runners,
		checkToken: func(ctx context.Context, token string) (github.TokenCheck, string) {
			return github.CheckToken(ctx, http.DefaultClient, token)
		},
		reconfigure:    reconfigure,
		cfg:            cfg,
		events:         events,
		validateEditor: validateEditor,
		validateLaunch: validateLaunch,
		quit:           quit,
		wakeChrome:     wakeChrome,
		linear:         lineartools.New(linearCommand, linearEnv),
	}
}

// Load shows config.json as it stands, so a Save never writes back a stale
// copy of a hand edit, an environment override or an expanded ~.
func (s *Settings) Load() *qroutonv1.SettingsView {
	cfg := s.cfg.Snapshot()
	file, err := config.ReadFile()
	waiting := err == nil && s.waitsForRestart(cfg, file)
	if err != nil {
		file = cfg
	}
	in := settingsInput(file)
	for _, row := range in.Thoughts.Roots {
		_, err := os.Stat(config.ExpandHome(row.Path))
		row.Missing = errors.Is(err, fs.ErrNotExist)
	}
	return &qroutonv1.SettingsView{
		Orgs: in.Orgs, Root: in.Root, Editor: in.Editor, Launch: in.Launch,
		Linear: s.linearView(), Stickers: in.Stickers, Chime: in.Chime, UiScale: in.UiScale,
		UiScaleSteps: int32s(config.UIScaleSteps()),
		Thoughts:     &qroutonv1.ThoughtsView{DefaultRoot: in.Thoughts.DefaultRoot, Roots: in.Thoughts.Roots, Derived: config.DefaultThoughtsRoot(in.Root)},
		Pinned:       &qroutonv1.SettingsPinned{Root: config.RootOverridden(), Orgs: config.OrgsOverridden()},
		Runners:      s.runnerLegend(), SupportsBaseline: true,
		RestartRequired: proto.Bool(waiting),
	}
}

// waitsForRestart is whether file holds folders that only a fresh daemon takes up.
func (s *Settings) waitsForRestart(live, file *config.Config) bool {
	return restartRequired(live, s.pinnedRoot, file) || thoughtsRoutingChanged(live, file)
}

func settingsInput(file *config.Config) *qroutonv1.SettingsInput {
	root := file.Root
	if strings.TrimSpace(root) == "" {
		root = config.DefaultRoot()
	}
	launch := ""
	if len(file.Launch) > 0 {
		if b, err := json.MarshalIndent(file.Launch, "", "  "); err == nil {
			launch = string(b)
		}
	}
	thoughts := &qroutonv1.ThoughtsInput{DefaultRoot: file.Thoughts.Default}
	for _, r := range file.Thoughts.Roots {
		thoughts.Roots = append(thoughts.Roots, &qroutonv1.ThoughtsRow{Id: r.ID, Path: r.Path, Orgs: strings.Join(r.Orgs, thoughtsOrgJoin)})
	}
	return &qroutonv1.SettingsInput{
		Orgs: slices.Clone(file.Orgs), Root: root, Editor: quotedCommand(file.Editor), Launch: launch,
		Stickers: stickerMessages(file.EffectiveStickers()), Chime: !file.Quiet, UiScale: int32(file.EffectiveUIScale()), Thoughts: thoughts,
	}
}

func (s *Settings) runnerLegend() []*qroutonv1.RunnerLegend {
	legend := []*qroutonv1.RunnerLegend{}
	if s.runners == nil {
		return legend
	}
	runners, err := s.runners()
	if err != nil {
		return legend
	}
	for _, r := range runners {
		legend = append(legend, &qroutonv1.RunnerLegend{Id: r.ID, Label: r.Label, DefaultCommand: quotedCommand(r.DefaultCommand)})
	}
	return legend
}

func thoughtsFromInput(in *qroutonv1.ThoughtsInput) config.Thoughts {
	out := config.Thoughts{Default: strings.TrimSpace(in.GetDefaultRoot())}
	for _, row := range in.GetRoots() {
		out.Roots = append(out.Roots, config.ThoughtsRoot{
			ID:   strings.TrimSpace(row.GetId()),
			Path: strings.TrimSpace(row.GetPath()),
			Orgs: config.NormaliseOrgs(strings.Split(row.GetOrgs(), thoughtsOrgSplit)),
		})
	}
	return out
}

// expandThoughts resolves ~ for the live config, which routes new sessions by these paths.
func expandThoughts(in config.Thoughts) config.Thoughts {
	out := config.Thoughts{Default: config.ExpandHome(in.Default)}
	for _, r := range in.Roots {
		out.Roots = append(out.Roots, config.ThoughtsRoot{ID: r.ID, Path: config.ExpandHome(r.Path), Orgs: slices.Clone(r.Orgs)})
	}
	return out
}

func quotedCommand(argv []string) string {
	words := slices.Clone(argv)
	for i, word := range words {
		parsed, err := shlex.Split(word)
		if err != nil || len(parsed) != 1 || parsed[0] != word {
			words[i] = launch.ShellQuote(word)
		}
	}
	return strings.Join(words, " ")
}

func (s *Settings) Save(in *qroutonv1.SettingsInput) (*qroutonv1.SaveResult, error) {
	return s.SaveChanges(in, nil)
}

func (s *Settings) mergeSettings(next, live *config.Config, base, draft *qroutonv1.SettingsInput) error {
	latest := settingsInput(next)
	merged := proto.CloneOf(latest)
	current, original, edited := latest.ProtoReflect(), base.ProtoReflect(), draft.ProtoReflect()
	fields := current.Descriptor().Fields()
	var concurrent []int
	for i := 0; i < fields.Len(); i++ {
		field := fields.Get(i)
		before, after := original.Get(field), edited.Get(field)
		if before.Equal(after) {
			continue
		}
		if !current.Get(field).Equal(before) {
			concurrent = append(concurrent, i)
		}
		if edited.Has(field) {
			merged.ProtoReflect().Set(field, after)
		} else {
			merged.ProtoReflect().Clear(field)
		}
	}
	// An identical sticker addition already has an ID from the first save.
	if !slices.EqualFunc(latest.Stickers, base.Stickers, func(a, b *qroutonv1.Sticker) bool { return proto.Equal(a, b) }) && len(merged.Stickers) == len(latest.Stickers) {
		merged = proto.CloneOf(merged)
		for i, s := range merged.Stickers {
			assigned := latest.Stickers[i].Id
			if s.Id == "" && !slices.ContainsFunc(base.Stickers, func(old *qroutonv1.Sticker) bool { return old.Id == assigned }) {
				s.Id = assigned
			}
		}
	}
	if err := s.applySettings(merged, next, live); err != nil {
		return err
	}
	if len(concurrent) == 0 {
		return nil
	}
	// Compare what would be stored, including normalized commands and JSON.
	saved := settingsInput(next).ProtoReflect()
	for _, i := range concurrent {
		field := fields.Get(i)
		if !current.Get(field).Equal(saved.Get(field)) {
			return ErrSettingsChanged
		}
	}
	return nil
}

func (s *Settings) SaveChanges(in, baseline *qroutonv1.SettingsInput) (*qroutonv1.SaveResult, error) {
	result := &qroutonv1.SaveResult{}
	// The checks look for programs while they hold up every launch.
	if err := settled(); err != nil {
		return nil, err
	}
	err := saveConfig(s.cfg, s.pinnedRoot, func(next, live *config.Config) error {
		if baseline != nil {
			if err := s.mergeSettings(next, live, baseline, in); err != nil {
				return err
			}
		} else if err := s.applySettings(in, next, live); err != nil {
			return err
		}
		return createSettingsRoot(resolvedRoot(next.Root))
	}, s.reconfigure, func(current, live *config.Config, restart bool) {
		labelsChanged := !slices.Equal(current.EffectiveStickers(), live.EffectiveStickers())
		result.RestartRequired = restart
		if labelsChanged && s.wakeChrome != nil {
			s.wakeChrome()
		}
		if uiScale := live.EffectiveUIScale(); current.EffectiveUIScale() != uiScale {
			s.events.UIScale(uiScale)
		}
	})
	if err != nil {
		return nil, err
	}
	return result, nil
}

func (s *Settings) applySettings(in *qroutonv1.SettingsInput, next, live *config.Config) error {
	var orgs []string
	var root string
	var err error
	if config.OrgsOverridden() && len(config.NormaliseOrgs(in.GetOrgs())) == 0 {
		root, _, err = validateRoot(in.GetRoot())
	} else {
		orgs, root, _, err = validateOwnersAndRoot(in.GetOrgs(), in.GetRoot())
	}
	if err != nil {
		return err
	}

	editor, err := shlex.Split(in.GetEditor())
	if err != nil {
		return settingsRefused(settingsFieldEditor, err)
	}
	if len(editor) > 0 && s.validateEditor != nil {
		if err := s.validateEditor(editor); err != nil {
			return settingsRefused(settingsFieldEditor, err)
		}
	}

	var launch map[string][]string
	if trimmed := strings.TrimSpace(in.GetLaunch()); trimmed != "" {
		if err := json.Unmarshal([]byte(trimmed), &launch); err != nil {
			return settingsRefused(settingsFieldLaunch, err)
		}
		if s.validateLaunch != nil {
			if err := s.validateLaunch(launch); err != nil {
				return settingsRefused(settingsFieldLaunch, err)
			}
		}
	}
	stickers, err := validateStickers(stickersFrom(in.GetStickers()))
	if err != nil {
		return err
	}
	uiScale, err := validateUIScale(int(in.GetUiScale()))
	if err != nil {
		return err
	}

	thoughts := thoughtsFromInput(in.GetThoughts())
	candidate := live.Snapshot()
	candidate.Root, candidate.Thoughts = root, thoughts
	if err := config.CheckThoughts(candidate); err != nil {
		return settingsRefused(settingsFieldThoughts, err)
	}
	if next.Root != "" || root != config.DefaultRoot() {
		next.Root = root
	}
	next.Orgs, next.Thoughts = orgs, thoughts
	if !config.OrgsOverridden() {
		live.Orgs = orgs
	}
	live.Thoughts = expandThoughts(thoughts)
	for _, c := range []*config.Config{next, live} {
		c.Editor, c.Launch = editor, launch
		c.Stickers, c.StickerLabels = &stickers, nil
		c.Quiet = !in.GetChime()
		c.UIScale = storedUIScale(uiScale)
	}
	return nil
}

// validateStickers trims labels and gives each new sticker an id. Ids are
// random so a removed sticker's id never comes back onto a session.
func validateStickers(in []config.Sticker) ([]config.Sticker, error) {
	out := make([]config.Sticker, 0, len(in))
	seen := map[[2]string]bool{}
	for i, s := range in {
		field := fmt.Sprintf(stickerFieldFormat, settingsFieldStickers, i)
		s.Label = strings.TrimSpace(s.Label)
		if s.Label == "" {
			return nil, settingsRefusedText(field, settingsEmpty)
		}
		if err := config.CheckSticker(s); err != nil {
			return nil, settingsRefused(field, err)
		}
		pair := [2]string{s.Colour, s.Symbol}
		if seen[pair] {
			return nil, settingsRefused(field, ErrStickerDuplicate)
		}
		seen[pair] = true
		if s.ID == "" {
			s.ID = randomid.Hex(stickerIDBytes)
		}
		out = append(out, s)
	}
	return out, nil
}

// validateUIScale reads an unset scale as the default.
func validateUIScale(percent int) (int, error) {
	if percent == 0 {
		return config.UIScaleDefault, nil
	}
	if !config.ValidUIScale(percent) {
		return 0, settingsRefused(settingsFieldUIScale, ErrUIScale)
	}
	return percent, nil
}

func storedUIScale(percent int) int {
	if percent == config.UIScaleDefault {
		return 0
	}
	return percent
}

// AdjustUIScale steps the scale in or out within its bounds, or resets it,
// saving and announcing only a change.
func (s *Settings) AdjustUIScale(action string) (int, error) {
	var scale int
	err := s.cfg.Transact(func(snapshot *config.Config) error {
		current := snapshot.EffectiveUIScale()
		var err error
		scale, err = NextUIScale(current, action)
		if err != nil {
			return err
		}
		if scale == current {
			return nil
		}
		onDisk, err := config.ReadFile()
		if err != nil {
			return err
		}
		onDisk.UIScale = storedUIScale(scale)
		if err := config.Save(onDisk); err != nil {
			return err
		}
		live := snapshot.Snapshot()
		live.UIScale = onDisk.UIScale
		s.cfg.Replace(live)
		s.events.UIScale(scale)
		return nil
	})
	if err != nil {
		return 0, err
	}
	return scale, nil
}

// UIScale is the configured scale, which a window opens at.
func (s *Settings) UIScale() int {
	if s.cfg == nil {
		return config.UIScaleDefault
	}
	return s.cfg.EffectiveUIScale()
}

func NextUIScale(current int, action string) (int, error) {
	switch action {
	case uiScaleActionIn:
		return min(current+config.UIScaleStep, config.UIScaleMax), nil
	case uiScaleActionOut:
		return max(current-config.UIScaleStep, config.UIScaleMin), nil
	case uiScaleActionReset:
		return config.UIScaleDefault, nil
	default:
		return 0, fmt.Errorf("%w: %q", ErrUIScaleAction, action)
	}
}

// GitHubStatus checks the credential each time it is asked, so Check again sees
// a gh install or sign-in that happened since.
func (s *Settings) GitHubStatus(ctx context.Context) *qroutonv1.GitHubStatus {
	_ = environ.Settle(ctx)
	ctx, cancel := context.WithTimeout(ctx, githubCheckTimeout)
	defer cancel()
	state, token := github.ResolveCredential(ctx)
	status := &qroutonv1.GitHubStatus{State: string(state), Variable: github.TokenEnvVar()}
	if token == "" {
		return status
	}
	check, login := s.checkToken(ctx, token)
	status.Check, status.Login = string(check), login
	return status
}

// Relaunch lets the requesting desktop replace itself. Only settings pinned
// to the host lifetime need an idle daemon to hand over first.
func (s *Settings) Relaunch() error {
	if s.applyHost != nil {
		return s.cfg.Transact(func(live *config.Config) error {
			next, err := config.ReadFile()
			if err != nil {
				return err
			}
			if s.waitsForRestart(live, next) {
				return s.applyHost()
			}
			return nil
		})
	}
	if s.relaunch == nil || s.quit == nil {
		return ErrNoRelaunch
	}
	if err := s.cfg.Transact(func(*config.Config) error { return s.relaunch() }); err != nil {
		return err
	}
	s.quit()
	return nil
}

// Reload applies hand edits to config.json. Pending means the edit moves the
// sessions root or the thoughts folders, which only a fresh daemon can take up.
func (s *Settings) Reload() (pending bool, warnings []string, err error) {
	err = s.cfg.Transact(func(current *config.Config) error {
		file, err := config.ReadFile()
		if err != nil {
			return err
		}
		live, err := config.Load()
		if err != nil {
			return err
		}
		warnings = live.Warnings()
		pending = s.waitsForRestart(current, file)
		live.Root, live.Thoughts = current.Root, current.Thoughts
		s.cfg.Replace(live)
		if scale := live.EffectiveUIScale(); scale != current.EffectiveUIScale() {
			s.events.UIScale(scale)
		}
		if s.wakeChrome != nil {
			s.wakeChrome()
		}
		return nil
	})
	return pending, warnings, err
}

// OpenConfig writes config.json first when it does not exist yet, so the editor
// has a file to open.
func (s *Settings) OpenConfig(client FileClient) error {
	if !client.Supports(CapabilityOpenText) {
		return ErrNoOpenTextCommand
	}
	if _, err := os.Stat(config.Path()); errors.Is(err, fs.ErrNotExist) {
		if err := s.cfg.Transact(func(*config.Config) error {
			onDisk, err := config.ReadFile()
			if err != nil {
				return err
			}
			return config.Save(onDisk)
		}); err != nil {
			return err
		}
	}
	if err := client.OpenText(config.Path()); err != nil {
		return fmt.Errorf("%w: %w", ErrOpenConfig, err)
	}
	return nil
}

// InstallLinear writes qrouton's openIssue entry at once; Cancel does not undo it.
func (s *Settings) InstallLinear() (*qroutonv1.LinearView, error) {
	if err := s.linear.Install(); err != nil {
		return s.linearView(), err
	}
	return s.linearView(), nil
}

func (s *Settings) linearView() *qroutonv1.LinearView {
	view := &qroutonv1.LinearView{Path: lineartools.ConfigPath}
	snippet, err := s.linear.Snippet()
	if err != nil {
		view.Error = err.Error()
		return view
	}
	view.Snippet = snippet
	replaces, err := s.linear.Replaces()
	if err != nil {
		view.Error = err.Error()
	}
	view.Replaces = replaces
	return view
}

// saveConfig writes next over config.json as written and publishes live over
// the running config. Live keeps the boot Root used by the rail scanner, and a
// Root that needs a restart holds back the thoughts too, since the live default
// still derives from the old one.
func saveConfig(cfg *config.Config, pinnedRoot string, mutate func(next, live *config.Config) error,
	reconfigure func(*config.Config) error, publish func(current, live *config.Config, restart bool)) error {
	return cfg.Transact(func(snapshot *config.Config) error {
		next, live, restart, err := stageConfig(snapshot, pinnedRoot, true, mutate)
		if err != nil {
			return err
		}
		if err := checkLiveThoughts(live); err != nil {
			return err
		}
		if err := commitLive(cfg, snapshot, next, live, reconfigure); err != nil {
			return err
		}
		if publish != nil {
			publish(snapshot, live, restart)
		}
		return nil
	})
}

func checkLiveThoughts(live *config.Config) error {
	if err := config.CheckThoughts(live); err != nil {
		return settingsRefused(settingsFieldThoughts, err)
	}
	return nil
}

// stageConfig builds the file copy from config.json as written and the live copy
// from the running config. Until a restart, live keeps the root and thoughts it booted with.
func stageConfig(snapshot *config.Config, pinnedRoot string, holdThoughts bool, mutate func(next, live *config.Config) error) (next, live *config.Config, restart bool, err error) {
	onDisk, err := config.ReadFile()
	if err != nil {
		return nil, nil, false, err
	}
	next, live = onDisk.Snapshot(), snapshot.Snapshot()
	if err := mutate(next, live); err != nil {
		return nil, nil, false, err
	}
	live.Root = snapshot.Root
	restart = restartRequired(snapshot, pinnedRoot, next) || (holdThoughts && thoughtsRoutingChanged(snapshot, next))
	if restart {
		live.Thoughts = snapshot.Thoughts
	}
	return next, live, restart, nil
}

// commitLive reindexes before it writes or publishes anything, so routing and
// search never disagree. A failed write puts the old index back.
func commitLive(cfg, current, next, live *config.Config, reconfigure func(*config.Config) error) error {
	reindex := reconfigure != nil && !slices.Equal(ThoughtsProfiles(current), ThoughtsProfiles(live))
	if reindex {
		if err := reconfigure(live); err != nil {
			return settingsRefused(settingsFieldThoughts, err)
		}
	}
	if err := config.Save(next); err != nil {
		if reindex {
			err = errors.Join(err, reconfigure(current))
		}
		return err
	}
	cfg.Replace(live)
	return nil
}

// restartRequired compares the saved root with the one this process runs on.
// While QROUTON_ROOT pins the live root, that is the file's root at boot.
func restartRequired(live *config.Config, pinnedRoot string, next *config.Config) bool {
	saved := resolvedRoot(next.Root)
	if pinnedRoot != "" {
		return saved != pinnedRoot
	}
	return saved != filepath.Clean(live.Root)
}

// thoughtsRoutingChanged compares the saved thoughts folders with the ones the
// running process routes by. Routing changes apply at the next launch.
func thoughtsRoutingChanged(live, next *config.Config) bool {
	saved := next.Snapshot()
	saved.Root = live.Root
	return saved.ThoughtsFingerprint() != live.ThoughtsFingerprint()
}

func pinnedFileRoot() string {
	if !config.RootOverridden() {
		return ""
	}
	file, err := config.ReadFile()
	if err != nil {
		return ""
	}
	return resolvedRoot(file.Root)
}

func resolvedRoot(root string) string {
	if strings.TrimSpace(root) == "" {
		root = config.DefaultRoot()
	}
	return filepath.Clean(config.ExpandHome(strings.TrimSpace(root)))
}

func validateOwnersAndRoot(owners []string, rawRoot string) (orgs []string, root, expanded string, err error) {
	orgs = config.NormaliseOrgs(owners)
	if len(owners) != 0 && len(orgs) == 0 {
		return nil, "", "", settingsRefused(settingsFieldOrgs, ErrNoOwners)
	}
	root, expanded, err = validateRoot(rawRoot)
	return orgs, root, expanded, err
}

// Preserve a leading ~ in the file while comparing expanded paths.
func validateRoot(raw string) (stored, expanded string, err error) {
	stored = strings.TrimSpace(raw)
	if stored == "" {
		return "", "", settingsRefusedText(settingsFieldRoot, settingsEmpty)
	}
	expanded = filepath.Clean(config.ExpandHome(stored))
	return stored, expanded, nil
}

func createSettingsRoot(expanded string) error {
	if err := os.MkdirAll(expanded, 0o755); err != nil {
		return settingsRefused(settingsFieldRoot, err)
	}
	return nil
}
