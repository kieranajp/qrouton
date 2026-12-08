package core

import (
	"os"
	"path/filepath"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/placement"
	"github.com/kieranajp/qrouton/internal/session"
)

type placementStubs struct {
	report placement.Report
	scans  int
	moved  [][]string
}

func newTestPlacement(t *testing.T, cfg *config.Config, report placement.Report) (*Placement, *Sessions, *placementStubs) {
	t.Helper()
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	if err := config.Save(cfg); err != nil {
		t.Fatal(err)
	}
	reg := newSessions()
	stubs := &placementStubs{report: report}
	p := newPlacement(cfg, reg)
	p.scan = func(*config.Config) (placement.Report, error) { stubs.scans++; return stubs.report, nil }
	p.move = func(_ *config.Config, slugs []string) []placement.Outcome {
		stubs.moved = append(stubs.moved, slugs)
		return []placement.Outcome{{Slug: slugs[0], Result: placement.ResultMoved}}
	}
	return p, reg, stubs
}

func misplacedReport() placement.Report {
	return placement.Report{Items: []placement.Item{{
		Slug: "kraken", Name: "Kraken", State: placement.StateMisplaced,
		From: placement.Root{ID: "work", Path: "/work"},
		To:   placement.Root{ID: config.DefaultThoughtsID, Path: "/default"},
	}}}
}

func TestAPlacementCheckWaitsForFirstRunAndThenRaisesThePopup(t *testing.T) {
	cfg := &config.Config{Root: t.TempDir()}
	p, reg, _ := newTestPlacement(t, cfg, misplacedReport())
	p.CheckOnce()
	if reg.Placing() || checkedLive(cfg) {
		t.Fatalf("before first run: placing %v, checked %v", reg.Placing(), checkedLive(cfg))
	}
	cfg.Replace(&config.Config{Root: cfg.Root, Welcomed: true})
	p.CheckOnce()
	if !reg.Placing() {
		t.Fatal("the check did not raise the popup once first run was done")
	}
}

func TestFinishingFirstRunRunsThePlacementCheckWithoutARelaunch(t *testing.T) {
	root := t.TempDir()
	cfg := &config.Config{Root: root}
	p, reg, _ := newTestPlacement(t, cfg, misplacedReport())
	f := newFirstRun(cfg, reg.Touch, nil, nil, nil)
	f.onWelcomed = p.CheckOnce
	result, err := f.Save(&qroutonv1.FirstRunInput{Orgs: []string{"acme"}, Root: root})
	if err != nil || result.Relaunching {
		t.Fatalf("Save = %+v, %v", result, err)
	}
	if !reg.Placing() {
		t.Fatal("completing onboarding did not raise the popup for a misplaced session")
	}
}

// Catches New leaving first run unwired from the placement check, so finishing
// onboarding without a relaunch never offers to move a misplaced session.
func TestACoresFirstRunRunsItsPlacementCheck(t *testing.T) {
	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	root := t.TempDir()
	cfg := &config.Config{Root: root}
	if err := config.Save(cfg); err != nil {
		t.Fatal(err)
	}
	kernel := testWorkbench(t, newFakeClient(), workbenchOptions{Options: Options{Root: root, Config: cfg}})
	kernel.Placement.scan = func(*config.Config) (placement.Report, error) { return misplacedReport(), nil }
	if result, err := kernel.FirstRun.Save(&qroutonv1.FirstRunInput{Orgs: []string{"acme"}, Root: root}); err != nil || result.Relaunching {
		t.Fatalf("Save = %+v, %v", result, err)
	}
	waitFor(t, "the placement popup", kernel.Sessions.Placing)
}

func TestNothingMisplacedSetsTheFlagWithoutAnOverlay(t *testing.T) {
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true}
	p, reg, _ := newTestPlacement(t, cfg, placement.Report{})
	p.CheckOnce()
	if reg.Placing() {
		t.Fatal("overlay raised with nothing misplaced")
	}
	if !checkedOnDisk(t) || !checkedLive(cfg) {
		t.Fatal("flag not recorded in the file and the live config")
	}
}

func TestOnlySkippedSessionsStillRaiseTheOverlay(t *testing.T) {
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true}
	skipped := placement.Report{Items: []placement.Item{
		{Slug: "far", State: placement.StateSkipped, Reason: placement.ReasonCrossDevice},
		{Slug: "taken", State: placement.StateSkipped, Reason: placement.ReasonConflict},
	}}
	p, reg, _ := newTestPlacement(t, cfg, skipped)
	p.CheckOnce()
	if !reg.Placing() {
		t.Fatal("overlay not raised for sessions that are misplaced but cannot move")
	}
	if checkedOnDisk(t) {
		t.Fatal("flag set before the user answered")
	}
	if view := p.Report(); len(view.Misplaced) != 0 || len(view.Skipped) != 2 {
		t.Fatalf("view = %+v", view)
	}
}

func TestAMisplacedSessionRaisesTheOverlayAndLeavesTheFlagUnset(t *testing.T) {
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true}
	p, reg, _ := newTestPlacement(t, cfg, misplacedReport())
	p.CheckOnce()
	if !reg.Placing() {
		t.Fatal("overlay not raised")
	}
	if checkedOnDisk(t) {
		t.Fatal("flag set before the user answered")
	}
	view := p.Report()
	if len(view.Misplaced) != 1 || !view.Misplaced[0].Leaving || view.LeavingNote == "" {
		t.Fatalf("view = %+v", view)
	}
}

func TestMoveForwardsTheTickedSlugs(t *testing.T) {
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true}
	p, _, stubs := newTestPlacement(t, cfg, misplacedReport())
	out := p.Move([]string{"kraken"})
	if len(stubs.moved) != 1 || stubs.moved[0][0] != "kraken" || out[0].Result != placement.ResultMoved {
		t.Fatalf("moved %v, outcomes %v", stubs.moved, out)
	}
}

func TestClosingRecordsTheCheckUnlessAMoveIsStillPending(t *testing.T) {
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true}
	pending := placement.Report{Items: []placement.Item{{Slug: "kraken", State: placement.StatePending}}}
	p, reg, stubs := newTestPlacement(t, cfg, pending)
	reg.SetPlacing(true)
	if err := p.Close(); err != nil {
		t.Fatal(err)
	}
	if reg.Placing() || checkedOnDisk(t) {
		t.Fatalf("placing %v, flag %v", reg.Placing(), checkedOnDisk(t))
	}
	stubs.report = misplacedReport()
	if err := p.Close(); err != nil {
		t.Fatal(err)
	}
	if !checkedOnDisk(t) {
		t.Fatal("closing with no pending move left the flag unset")
	}
}

func TestMarkingTheCheckKeepsAFolderChangeWaitingForARelaunch(t *testing.T) {
	root := t.TempDir()
	live := &config.Config{Root: root, Welcomed: true}
	p, _, _ := newTestPlacement(t, live, placement.Report{})
	saved := &config.Config{Root: root, Welcomed: true, Thoughts: config.Thoughts{Roots: []config.ThoughtsRoot{
		{ID: "work", Path: t.TempDir(), Orgs: []string{"acme"}},
	}}}
	if err := config.Save(saved); err != nil {
		t.Fatal(err)
	}
	if !p.relaunchPending() {
		t.Fatal("a saved shared folder was not reported as waiting")
	}
	if err := p.markChecked(); err != nil {
		t.Fatal(err)
	}
	if got := savedConfig(t); len(got.Thoughts.Roots) != 1 || got.ThoughtsPlacement != live.ThoughtsFingerprint() {
		t.Fatalf("saved = %+v", got)
	}
	if len(live.Snapshot().Thoughts.Roots) != 0 {
		t.Fatal("the live routing changed before a relaunch")
	}
	if p.Report().RelaunchNote == "" {
		t.Fatal("the overlay does not mention the pending relaunch")
	}
}

func TestAManualCheckOffersWhatTheAutomaticRunSkipped(t *testing.T) {
	cfg := checkedConfig(t.TempDir())
	skipped := placement.Report{Items: []placement.Item{{Slug: "kraken", State: placement.StateSkipped, Reason: placement.ReasonAgentRunning}}}
	p, reg, stubs := newTestPlacement(t, cfg, skipped)
	p.CheckOnce()
	if reg.Placing() {
		t.Fatal("the automatic run ran again")
	}
	stubs.report = misplacedReport()
	if err := p.Check(); err != nil {
		t.Fatal(err)
	}
	if !reg.Placing() || len(p.Report().Misplaced) != 1 {
		t.Fatalf("placing %v, view %+v", reg.Placing(), p.Report())
	}
}

func TestClosingAManualCheckLeavesTheFlagAlone(t *testing.T) {
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true}
	p, reg, _ := newTestPlacement(t, cfg, misplacedReport())
	if err := p.Check(); err != nil {
		t.Fatal(err)
	}
	if err := p.Close(); err != nil {
		t.Fatal(err)
	}
	if reg.Placing() || checkedOnDisk(t) || checkedLive(cfg) {
		t.Fatalf("placing %v, flag %v", reg.Placing(), checkedOnDisk(t))
	}
}

func TestPlacementOperationsNeverOverlap(t *testing.T) {
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true}
	p, _, _ := newTestPlacement(t, cfg, placement.Report{})
	var active, peak atomic.Int32
	enter := func() {
		n := active.Add(1)
		for {
			old := peak.Load()
			if n <= old || peak.CompareAndSwap(old, n) {
				break
			}
		}
		time.Sleep(5 * time.Millisecond)
		active.Add(-1)
	}
	p.scan = func(*config.Config) (placement.Report, error) { enter(); return placement.Report{}, nil }
	p.move = func(_ *config.Config, slugs []string) []placement.Outcome { enter(); return nil }
	var wg sync.WaitGroup
	for range 4 {
		wg.Add(4)
		go func() { defer wg.Done(); p.CheckOnce() }()
		go func() { defer wg.Done(); _ = p.Check() }()
		go func() { defer wg.Done(); p.Move([]string{"a"}) }()
		go func() { defer wg.Done(); _ = p.Close() }()
	}
	wg.Wait()
	if peak.Load() != 1 {
		t.Fatalf("%d operations ran at once", peak.Load())
	}
}

func TestRecoveryScansEveryLaunchEvenAfterTheFlagIsSet(t *testing.T) {
	cfg := checkedConfig(t.TempDir())
	p, reg, stubs := newTestPlacement(t, cfg, misplacedReport())
	p.CheckOnce()
	if stubs.scans != 1 {
		t.Fatalf("scans = %d, want the recovery scan to run", stubs.scans)
	}
	if reg.Placing() {
		t.Fatal("a misplaced session raised the popup a second time")
	}
}

func TestAPendingRecoveryRaisesThePopupOnAnyLaunch(t *testing.T) {
	pending := placement.Report{Items: []placement.Item{{Slug: "crashed", Name: "Crashed", State: placement.StatePending, Detail: "denied"}}}
	for name, cfg := range map[string]*config.Config{
		"flag set":      checkedConfig(t.TempDir()),
		"automatic run": {Root: t.TempDir(), Welcomed: true},
	} {
		t.Run(name, func(t *testing.T) {
			p, reg, _ := newTestPlacement(t, cfg, pending)
			p.CheckOnce()
			if !reg.Placing() {
				t.Fatal("popup not raised")
			}
			if view := p.Report(); len(view.Pending) != 1 || view.Pending[0].Detail != "denied" {
				t.Fatalf("view = %+v", view)
			}
		})
	}
}

func TestACrashedManualMoveIsRepairedOnTheNextLaunchWithTheFlagSet(t *testing.T) {
	base, err := filepath.EvalSymlinks(t.TempDir())
	if err != nil {
		t.Fatal(err)
	}
	root, work := filepath.Join(base, "sessions"), filepath.Join(base, "work")
	def := filepath.Join(root, "thoughts")
	for _, d := range []string{def, work} {
		if err := os.MkdirAll(d, 0o755); err != nil {
			t.Fatal(err)
		}
	}
	cfg := &config.Config{Root: root, Welcomed: true,
		Thoughts: config.Thoughts{Roots: []config.ThoughtsRoot{{ID: "work", Path: work, Orgs: []string{"acme"}}}}}
	cfg.ThoughtsPlacement = cfg.ThoughtsFingerprint()
	created := time.Now()
	dir := filepath.Join(root, "kraken")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	m := session.Manifest{SchemaVersion: 2, Name: "kraken", Slug: "kraken", CreatedAt: created,
		Repos: []session.ManifestRepo{{Org: "acme", Name: "svc", WorktreePath: "src/svc"}}}
	if err := session.WriteManifest(dir, m); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join("..", "thoughts", "kraken"), filepath.Join(dir, "thoughts")); err != nil {
		t.Fatal(err)
	}
	moved := filepath.Join(work, "kraken")
	if err := os.MkdirAll(moved, 0o755); err != nil {
		t.Fatal(err)
	}
	mark := "kraken " + created.UTC().Format(time.RFC3339Nano)
	if err := os.WriteFile(filepath.Join(moved, ".thoughtsmove"), []byte(mark), 0o644); err != nil {
		t.Fatal(err)
	}

	t.Setenv("XDG_CONFIG_HOME", t.TempDir())
	if err := config.Save(cfg); err != nil {
		t.Fatal(err)
	}
	reg := newSessions()
	newPlacement(cfg, reg).CheckOnce()

	if target, err := os.Readlink(filepath.Join(dir, "thoughts")); err != nil || target != moved {
		t.Fatalf("link = %q, %v, want %q", target, err, moved)
	}
	if _, err := os.Stat(filepath.Join(moved, ".thoughtsmove")); err == nil {
		t.Fatal("marker left behind")
	}
	if reg.Placing() {
		t.Fatal("a repaired move raised the popup")
	}
}

func checkedConfig(root string) *config.Config {
	cfg := &config.Config{Root: root, Welcomed: true}
	cfg.ThoughtsPlacement = cfg.ThoughtsFingerprint()
	return cfg
}

func checkedOnDisk(t *testing.T) bool {
	t.Helper()
	saved := savedConfig(t)
	return saved.ThoughtsPlacement != "" && saved.ThoughtsPlacement == (&config.Config{Root: saved.Root, Thoughts: saved.Thoughts}).ThoughtsFingerprint()
}

func checkedLive(cfg *config.Config) bool {
	snap := cfg.Snapshot()
	return snap.ThoughtsPlacement != "" && snap.ThoughtsPlacement == snap.ThoughtsFingerprint()
}

func TestAChangedThoughtsFingerprintRaisesThePopupAgain(t *testing.T) {
	cfg := checkedConfig(t.TempDir())
	cfg.ThoughtsPlacement = "from-an-older-config"
	p, reg, _ := newTestPlacement(t, cfg, misplacedReport())
	p.CheckOnce()
	if !reg.Placing() {
		t.Fatal("a changed set of folders did not raise the popup")
	}
	if checkedOnDisk(t) {
		t.Fatal("the new fingerprint was recorded before the user answered")
	}
	if err := p.Close(); err != nil {
		t.Fatal(err)
	}
	if !checkedOnDisk(t) {
		t.Fatal("closing did not record the new fingerprint")
	}
}

func TestAnUnchangedThoughtsFingerprintStaysQuiet(t *testing.T) {
	cfg := checkedConfig(t.TempDir())
	p, reg, _ := newTestPlacement(t, cfg, misplacedReport())
	p.CheckOnce()
	if reg.Placing() {
		t.Fatal("an unchanged set of folders raised the popup")
	}
}

func TestTheLegacyCheckedFlagMigratesSilently(t *testing.T) {
	cfg := &config.Config{Root: t.TempDir(), Welcomed: true, ThoughtsPlacementChecked: true}
	p, reg, _ := newTestPlacement(t, cfg, misplacedReport())
	p.CheckOnce()
	if reg.Placing() {
		t.Fatal("the legacy flag raised the popup")
	}
	saved := savedConfig(t)
	if saved.ThoughtsPlacement != cfg.ThoughtsFingerprint() || saved.ThoughtsPlacementChecked {
		t.Fatalf("saved = fingerprint %q, legacy flag %v", saved.ThoughtsPlacement, saved.ThoughtsPlacementChecked)
	}
	if !checkedLive(cfg) {
		t.Fatal("the live config did not take the fingerprint")
	}
}
