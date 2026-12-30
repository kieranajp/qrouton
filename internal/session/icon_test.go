package session

import (
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

// Catches creation that stores no icon, and an edit that drops the stored one.
func TestAStoredIconSurvivesCreateLoadAndAnUnrelatedEdit(t *testing.T) {
	t.Parallel()
	root := t.TempDir()
	dir, err := Create(t.Context(), &config.Config{Root: root}, CreateRequest{Name: "otter", Mode: ModeAssistant}, nil)
	if err != nil {
		t.Fatal(err)
	}
	stored := loadManifest(t, dir).Icon
	if want := leastUsedIcon("otter", nil).names(); stored != want {
		t.Fatalf("created with icon %+v, want %+v", stored, want)
	}
	if err := SetMode(dir, ModeRPI); err != nil {
		t.Fatal(err)
	}
	if got := loadManifest(t, dir).Icon; got != stored {
		t.Fatalf("icon after an unrelated edit = %+v, want %+v", got, stored)
	}
}

// Catches an unknown object taking the known ink down with it, and an edit
// that replaces a newer build's name with this build's pick.
func TestAnUnknownObjectKeepsItsInkAndItsStoredName(t *testing.T) {
	t.Parallel()
	dir := t.TempDir()
	hashed := hashedIcon("otter")
	ink := qroutonv1.SessionInk_SESSION_INK_TEAL
	if hashed.Ink == ink {
		t.Fatal("the slug hashes to the stored ink, so this test proves nothing")
	}
	raw := `{"schemaVersion":2,"name":"Otter","slug":"otter","icon":{"object":"hoverboard","ink":"teal"},"repos":[]}`
	if err := os.WriteFile(sessionpaths.Manifest(dir), []byte(raw), 0o644); err != nil {
		t.Fatal(err)
	}
	if err := SetMode(dir, ModeAssistant); err != nil {
		t.Fatal(err)
	}
	m := loadManifest(t, dir)
	if want := (Icon{Object: "hoverboard", Ink: "teal"}); m.Icon != want {
		t.Fatalf("stored icon = %+v, want %+v", m.Icon, want)
	}
	if got, want := m.ResolvedIcon(), (ResolvedIcon{Object: hashed.Object, Ink: ink}); got != want {
		t.Fatalf("resolved icon = %+v, want %+v", got, want)
	}
}

// Catches a changed hash or first-release count, which would change the icon
// of every session that stores none.
func TestPinnedSlugsKeepTheirHashedPicks(t *testing.T) {
	t.Parallel()
	for slug, want := range map[string]Icon{
		"otter":            {Object: "wine_bottle", Ink: "lime"},
		"extract-billing":  {Object: "toaster", Ink: "blue"},
		"flaky-suite-4f3a": {Object: "jacket", Ink: "teal"},
		"webhook":          {Object: "key", Ink: "lavender"},
	} {
		if got := (Manifest{Slug: slug}).ResolvedIcon().names(); got != want {
			t.Errorf("%s = %+v, want %+v", slug, got, want)
		}
	}
}

func everyObjectOnce(ink qroutonv1.SessionInk) []Manifest {
	var out []Manifest
	for _, object := range enumValues[qroutonv1.SessionObject](qroutonv1.SessionObject_name) {
		out = append(out, Manifest{Slug: object.String(), Icon: ResolvedIcon{Object: object, Ink: ink}.names()})
	}
	return out
}

// Catches a pick that ignores the counts and repeats an object while one is free.
func TestTheLeastUsedPickTakesTheOnlyUnusedObject(t *testing.T) {
	t.Parallel()
	all := everyObjectOnce(qroutonv1.SessionInk_SESSION_INK_PEACH)
	for i, free := range all {
		used := append(append([]Manifest{}, all[:i]...), all[i+1:]...)
		if got := leastUsedIcon("otter", used).names().Object; got != free.Icon.Object {
			t.Fatalf("picked %s, want the unused %s", got, free.Icon.Object)
		}
	}
}

// Catches counting stored icons alone, which would repeat the object an older
// session already shows.
func TestTheLeastUsedPickCountsHashedSessions(t *testing.T) {
	t.Parallel()
	first := leastUsedIcon("otter", nil).Object
	older := Manifest{Slug: slugWith(t, "older", func(slug string) bool { return hashedIcon(slug).Object == first })}
	if got := leastUsedIcon("otter", []Manifest{older}).Object; got == first {
		t.Fatalf("picked %s, which an older session already shows", got)
	}
}

// Catches a tie broken by map order or chance, or by the same value for every slug.
func TestATiedPickDependsOnTheSlugAlone(t *testing.T) {
	t.Parallel()
	objects, inks := map[qroutonv1.SessionObject]bool{}, map[qroutonv1.SessionInk]bool{}
	for i := range 20 {
		slug := fmt.Sprintf("otter-%d", i)
		want := leastUsedIcon(slug, nil)
		objects[want.Object], inks[want.Ink] = true, true
		for range 20 {
			if got := leastUsedIcon(slug, nil); got != want {
				t.Fatalf("%s picked %+v, then %+v", slug, want, got)
			}
		}
	}
	if len(objects) < 2 || len(inks) < 2 {
		t.Fatalf("20 slugs share %d objects and %d inks", len(objects), len(inks))
	}
}

// Catches an ink chosen without regard to the object it goes on: here the only
// ink the object lacks is also the most used overall.
func TestAReusedObjectGetsAnInkItHasNotHad(t *testing.T) {
	t.Parallel()
	const object = qroutonv1.SessionObject_SESSION_OBJECT_MUG
	const lacking = qroutonv1.SessionInk_SESSION_INK_PINK
	var used []Manifest
	for _, ink := range enumValues[qroutonv1.SessionInk](qroutonv1.SessionInk_name) {
		if ink != lacking {
			used = append(used, Manifest{Icon: ResolvedIcon{Object: object, Ink: ink}.names()})
		}
	}
	for range len(used) + 1 {
		for _, m := range everyObjectOnce(lacking) {
			if m.Icon.Object != "mug" {
				used = append(used, m)
			}
		}
	}
	if got, want := leastUsedIcon("otter", used), (ResolvedIcon{Object: object, Ink: lacking}); got != want {
		t.Fatalf("picked %+v, want %+v", got, want)
	}
}

// Catches dropping the overall ink count, which would leave new objects free to
// share the inks already on show.
func TestAnUnusedObjectGetsTheInkUsedLeastOverall(t *testing.T) {
	t.Parallel()
	const rare = qroutonv1.SessionInk_SESSION_INK_LAVENDER
	var used []Manifest
	for _, ink := range enumValues[qroutonv1.SessionInk](qroutonv1.SessionInk_name) {
		if ink != rare {
			used = append(used, Manifest{Icon: ResolvedIcon{Object: qroutonv1.SessionObject_SESSION_OBJECT_MUG, Ink: ink}.names()})
		}
	}
	for i := range 10 {
		if got := leastUsedIcon(fmt.Sprintf("otter-%d", i), used).Ink; got != rare {
			t.Fatalf("picked %s, want %s", got, rare)
		}
	}
}

// Catches a sessions root that cannot be listed leaving a session without an icon.
func TestAFailedScanFallsBackToTheHashedPick(t *testing.T) {
	t.Parallel()
	file := filepath.Join(t.TempDir(), "root")
	if err := os.WriteFile(file, nil, 0o644); err != nil {
		t.Fatal(err)
	}
	if got, want := pickIcon(file, "otter"), hashedIcon("otter").names(); got != want {
		t.Fatalf("picked %+v, want %+v", got, want)
	}
}

// Catches a pick that does not hold the lock until its manifest is written. The
// slugs tie to the same object, so creations blind to each other would repeat it.
func TestSimultaneousCreationsStoreDifferentObjects(t *testing.T) {
	t.Parallel()
	first := leastUsedIcon("otter", nil).Object
	twin := slugWith(t, "twin", func(slug string) bool { return leastUsedIcon(slug, nil).Object == first })
	for range 20 {
		root := t.TempDir()
		var ready, done sync.WaitGroup
		ready.Add(2)
		icons, errs := make([]Icon, 2), make([]error, 2)
		for i, slug := range []string{"otter", twin} {
			done.Go(func() {
				var dir string
				dir, errs[i] = Create(t.Context(), &config.Config{Root: root}, CreateRequest{Name: slug, Mode: ModeAssistant}, func(p Progress) {
					if p.Step == ProgressManifest && p.Status == ProgressStarted {
						ready.Done()
						ready.Wait()
					}
				})
				if errs[i] == nil {
					var m Manifest
					m, errs[i] = Load(dir)
					icons[i] = m.Icon
				}
			})
		}
		done.Wait()
		if errs[0] != nil || errs[1] != nil {
			t.Fatal(errs)
		}
		if icons[0].Object == icons[1].Object {
			t.Fatalf("both sessions store %s", icons[0].Object)
		}
	}
}

// Catches a gap in the enum numbers or a first-release count past its end,
// either of which would let a pick name no object.
func TestEveryPickNamesARealIcon(t *testing.T) {
	t.Parallel()
	objects := enumValues[qroutonv1.SessionObject](qroutonv1.SessionObject_name)
	inks := enumValues[qroutonv1.SessionInk](qroutonv1.SessionInk_name)
	if len(objects) < hashedObjects || len(inks) < hashedInks {
		t.Fatalf("hashed picks reach %d objects and %d inks, but only %d and %d exist", hashedObjects, hashedInks, len(objects), len(inks))
	}
	for _, object := range objects {
		if !strings.HasPrefix(object.String(), objectPrefix) {
			t.Errorf("object %d has no name", object)
		}
	}
	for _, ink := range inks {
		if !strings.HasPrefix(ink.String(), inkPrefix) {
			t.Errorf("ink %d has no name", ink)
		}
	}
}

func slugWith(t *testing.T, prefix string, match func(string) bool) string {
	t.Helper()
	for i := range 10000 {
		if slug := fmt.Sprintf("%s-%d", prefix, i); match(slug) {
			return slug
		}
	}
	t.Fatal("no slug matched")
	return ""
}
