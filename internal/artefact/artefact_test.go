package artefact

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"sync"
	"testing"
	"time"

	"go.yaml.in/yaml/v3"

	"github.com/kieranajp/qrouton/internal/gittest"
	"github.com/kieranajp/qrouton/internal/markdown"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/prompts"
)

var now = time.Date(2026, 10, 12, 9, 30, 0, 0, time.Local)

func fixedAuthor(t *testing.T, name string) {
	t.Helper()
	oldConfig, oldGit, oldOS := configAuthor, gitAuthor, osAuthor
	t.Cleanup(func() { configAuthor, gitAuthor, osAuthor = oldConfig, oldGit, oldOS })
	configAuthor = func() string { return name }
	gitAuthor = func() string { return "" }
	osAuthor = func() string { return "" }
}

func newSession(t *testing.T, repos ...session.ManifestRepo) string {
	t.Helper()
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	root := t.TempDir()
	if err := os.MkdirAll(filepath.Join(root, "thoughts"), 0o755); err != nil {
		t.Fatal(err)
	}
	err := session.WriteManifest(root, session.Manifest{SchemaVersion: 2, Name: "Team sync", Slug: "team-sync", Repos: repos})
	if err != nil {
		t.Fatal(err)
	}
	return root
}

func frontmatterOf(t *testing.T, root, rel string) (map[string]any, string) {
	t.Helper()
	b, err := os.ReadFile(filepath.Join(root, rel))
	if err != nil {
		t.Fatal(err)
	}
	head, body, ok := strings.Cut(strings.TrimPrefix(string(b), "---\n"), "\n---\n")
	if !ok {
		t.Fatalf("no frontmatter in %q", b)
	}
	var fm map[string]any
	if err := yaml.Unmarshal([]byte(head), &fm); err != nil {
		t.Fatal(err)
	}
	return fm, body
}

func TestCreateNamesAndStampsAResearchDocument(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	rel, err := Create(root, "research", "Team: sync, \"quoted\"", now)
	if err != nil {
		t.Fatal(err)
	}
	want := filepath.Join("thoughts", "shared", "research", "R1-2026-10-12-team-sync-quoted.md")
	if rel != want {
		t.Fatalf("path = %q, want %q", rel, want)
	}
	fm, body := frontmatterOf(t, root, rel)
	for key, want := range map[string]any{
		"kind": "research", "title": "Team: sync, \"quoted\"", "author": "Kieran",
		"created": now.Format(time.RFC3339), "session": "team-sync",
	} {
		if fm[key] != want {
			t.Errorf("%s = %v, want %v", key, fm[key], want)
		}
	}
	if !strings.Contains(body, "# Team: sync, \"quoted\"") || strings.Contains(body, "<title>") {
		t.Fatalf("title not filled in body:\n%s", body)
	}
	b, _ := os.ReadFile(filepath.Join(root, rel))
	if title, ok := markdown.Title(string(b)); !ok || title != "Team: sync, \"quoted\"" {
		t.Fatalf("markdown title = %q, %v", title, ok)
	}
}

func TestCreateNumbersPastGapsAndIgnoresConflictCopies(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	dir := filepath.Join(sessionpaths.Thoughts(root), "plans")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	for _, name := range []string{"P1-a.md", "P4-b.md", "P9-b.sync-conflict-20261012-120000-ABCDEFG.md", ".P12-hidden.md"} {
		if err := os.WriteFile(filepath.Join(dir, name), []byte("x"), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	rel, err := Create(root, "plan", "Next", now)
	if err != nil {
		t.Fatal(err)
	}
	if filepath.Base(rel) != "P5-2026-10-12-next.md" {
		t.Fatalf("path = %q", rel)
	}
	if got := status.ArtifactID(rel); got != "P5" {
		t.Fatalf("id = %q", got)
	}
}

func TestCreateRetriesWhenTheNameIsTaken(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	dir := filepath.Join(sessionpaths.Thoughts(root), "specs")
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "S1-2026-10-12-same.md"), []byte("x"), 0o644); err != nil {
		t.Fatal(err)
	}
	old := nextNumber
	t.Cleanup(func() { nextNumber = old })
	nextNumber = func(string) int { return 1 }
	rel, err := Create(root, "spec", "Same", now)
	if err != nil {
		t.Fatal(err)
	}
	if filepath.Base(rel) != "S2-2026-10-12-same.md" {
		t.Fatalf("path = %q, want the retry to take S2", rel)
	}
}

func TestConcurrentCreatesWithDifferentTitlesGetDistinctNumbers(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	const n = 12
	paths := make([]string, n)
	var wg sync.WaitGroup
	for i := range n {
		wg.Add(1)
		go func() {
			defer wg.Done()
			rel, err := Create(root, "research", fmt.Sprintf("Topic %d", i), now)
			if err != nil {
				t.Error(err)
			}
			paths[i] = rel
		}()
	}
	wg.Wait()
	seen := map[string]bool{}
	for _, rel := range paths {
		id := status.ArtifactID(rel)
		if id == "" || seen[id] {
			t.Fatalf("ids repeat or are missing: %v", paths)
		}
		seen[id] = true
	}
}

func TestALongTitleGivesACappedSlugCutAtAHyphen(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	rel, err := Create(root, "plan", strings.Repeat("retry budgets ", 25), now)
	if err != nil {
		t.Fatal(err)
	}
	slug := strings.TrimSuffix(strings.TrimPrefix(filepath.Base(rel), "P1-2026-10-12-"), ".md")
	if len(slug) > slugLimit || strings.HasSuffix(slug, "-") || strings.HasPrefix(slug, "-") || !strings.HasSuffix(slug, "budgets") {
		t.Fatalf("slug = %q", slug)
	}
	if got := capSlug(strings.Repeat("a", 100)); len(got) != slugLimit {
		t.Fatalf("an unbroken slug was cut to %d", len(got))
	}
}

func TestCreateWritesTheSpecsOwnKeysAfterTheStamp(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	rel, err := Create(root, "spec", "Shape", now)
	if err != nil {
		t.Fatal(err)
	}
	fm, body := frontmatterOf(t, root, rel)
	if v, ok := fm["research"]; !ok || v != nil {
		t.Fatalf("research = %v, present %v", v, ok)
	}
	if !strings.Contains(body, "## Open questions\n\nNone.") {
		t.Fatalf("body:\n%s", body)
	}
}

func TestCreateFilesAnAuditUnderAudits(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	rel, err := Create(root, "audit", "Repo tells", now)
	if err != nil {
		t.Fatal(err)
	}
	if want := filepath.Join("thoughts", "shared", "audits", "A1-2026-10-12-repo-tells.md"); rel != want {
		t.Fatalf("path = %q, want %q", rel, want)
	}
	fm, body := frontmatterOf(t, root, rel)
	if fm["kind"] != "audit" {
		t.Errorf("kind = %v", fm["kind"])
	}
	if v, ok := fm["target"]; !ok || v != nil {
		t.Fatalf("target = %v, present %v", v, ok)
	}
	if !strings.Contains(body, "## Duplicated behaviour or facts") {
		t.Fatalf("body:\n%s", body)
	}
}

func TestCreateFilesATodoUnderTodos(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	rel, err := Create(root, "todo", "Rollout", now)
	if err != nil {
		t.Fatal(err)
	}
	if want := filepath.Join("thoughts", "shared", "todos", "T1-2026-10-12-rollout.md"); rel != want {
		t.Fatalf("path = %q, want %q", rel, want)
	}
	if fm, _ := frontmatterOf(t, root, rel); fm["kind"] != "todo" {
		t.Errorf("kind = %v", fm["kind"])
	}
}

func TestCreateRejectsAnUnknownKindNamingTheValidOnes(t *testing.T) {
	root := newSession(t)
	_, err := Create(root, "notes", "x", now)
	if !errors.Is(err, ErrUnknownKind) {
		t.Fatalf("err = %v", err)
	}
	for _, kind := range Kinds {
		if !strings.Contains(err.Error(), kind) {
			t.Errorf("error %q does not name %q", err, kind)
		}
	}
	if _, statErr := os.Stat(sessionpaths.Thoughts(root)); statErr == nil {
		t.Fatal("a rejected kind left thoughts behind")
	}
}

func TestCreateRejectsAKindWithoutATemplate(t *testing.T) {
	if _, err := Create(newSession(t), "explainer", "x", now); !errors.Is(err, ErrUnknownKind) {
		t.Fatalf("err = %v", err)
	}
}

func TestCreateRecordsRevisionsForReferenceAndEditingRepos(t *testing.T) {
	fixedAuthor(t, "Kieran")
	t.Setenv("XDG_CACHE_HOME", t.TempDir())
	root := t.TempDir()
	if err := os.MkdirAll(filepath.Join(root, "thoughts"), 0o755); err != nil {
		t.Fatal(err)
	}
	worktree := gittest.Worktree(t, filepath.Join(root, "src", "app"))
	head := gittest.Head(t, worktree)
	pinned := strings.Repeat("a", 40)
	err := session.WriteManifest(root, session.Manifest{SchemaVersion: 2, Slug: "s", Repos: []session.ManifestRepo{
		{Org: "o", Name: "app", Role: session.RepoRoleEditing, WorktreePath: "src/app"},
		{Org: "o", Name: "lib", Role: session.RepoRoleReference, Revision: pinned, WorktreePath: "src/lib"},
		{Org: "o", Name: "gone", Role: session.RepoRoleEditing, WorktreePath: "src/gone"},
	}})
	if err != nil {
		t.Fatal(err)
	}
	rel, err := Create(root, "research", "Revs", now)
	if err != nil {
		t.Fatal(err)
	}
	fm, _ := frontmatterOf(t, root, rel)
	revisions, _ := fm["revisions"].(map[string]any)
	if len(revisions) != 2 || revisions["o/app"] != head || revisions["o/lib"] != pinned {
		t.Fatalf("revisions = %v, want app at %s and lib at %s only", revisions, head, pinned)
	}
}

func TestAuthorFallsBackFromConfigToGitToTheLoginName(t *testing.T) {
	oldConfig, oldGit, oldOS := configAuthor, gitAuthor, osAuthor
	t.Cleanup(func() { configAuthor, gitAuthor, osAuthor = oldConfig, oldGit, oldOS })
	for _, tc := range []struct{ config, git, os, want string }{
		{"Cfg", "Git", "login", "Cfg"},
		{"", "Git\n", "login", "Git"},
		{"  ", "", "login", "login"},
		{"", "", "", ""},
	} {
		configAuthor = func() string { return tc.config }
		gitAuthor = func() string { return tc.git }
		osAuthor = func() string { return tc.os }
		if got := author(); got != tc.want {
			t.Errorf("author(%+v) = %q, want %q", tc, got, tc.want)
		}
	}
}

func TestCreateRefusesAKindFolderThatLinksOutOfTheThoughts(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	outside := t.TempDir()
	shared := sessionpaths.Thoughts(root)
	if err := os.MkdirAll(shared, 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(shared, "research")); err != nil {
		t.Fatal(err)
	}
	if _, err := Create(root, "research", "Escape", now); !errors.Is(err, ErrOutsideThoughts) {
		t.Fatalf("err = %v", err)
	}
	if entries, _ := os.ReadDir(outside); len(entries) != 0 {
		t.Fatalf("a file was written outside the thoughts: %v", entries)
	}
}

func TestCreateRefusesASharedFolderThatLinksOutOfTheThoughts(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	outside := t.TempDir()
	if err := os.MkdirAll(filepath.Join(root, "thoughts"), 0o755); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(outside, filepath.Join(root, "thoughts", "shared")); err != nil {
		t.Fatal(err)
	}
	if _, err := Create(root, "plan", "Escape", now); !errors.Is(err, ErrOutsideThoughts) {
		t.Fatalf("err = %v", err)
	}
	if entries, _ := os.ReadDir(outside); len(entries) != 0 {
		t.Fatalf("something was created outside the thoughts: %v", entries)
	}
}

func TestCreateRefusesASessionWithNoThoughtsLink(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	if err := os.Remove(filepath.Join(root, "thoughts")); err != nil {
		t.Fatal(err)
	}
	if _, err := Create(root, "research", "Nowhere", now); !errors.Is(err, ErrNoThoughtsLink) {
		t.Fatalf("err = %v", err)
	}
	if _, err := os.Lstat(filepath.Join(root, "thoughts")); err == nil {
		t.Fatal("a local thoughts directory was created")
	}
}

func createSectioned(root string, sections, fields []string) (string, error) {
	return CreateWithTemplates(root, Request{Kind: "audit", Title: "Screens", Sections: sections, Fields: fields}, now, prompts.Template)
}

// Catches a name that YAML or Markdown changes on the way into the file, which
// would leave its section unmatched.
func TestCreateWritesAnAuditItsOwnSectionsReadBackFrom(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	names := []string{"Settings: general", "Menus, tabs", "Rule #1", "__init__.py", "404", "Écran", "a_b*c*", "[x](y) <b> &amp; `z` ~~q~~", `C:\dir`, "null", " Padded ", "C #"}
	rel, err := createSectioned(root, names, []string{"Expected", "404"})
	if err != nil {
		t.Fatal(err)
	}
	b, err := os.ReadFile(filepath.Join(root, rel))
	if err != nil {
		t.Fatal(err)
	}
	text := string(b)
	audit := status.ReadAudit(text)
	want := slices.Clone(names)
	want[10] = "Padded"
	if !slices.Equal(audit.Headings, want) || !slices.Equal(audit.Fields, []string{"Expected", "404"}) || !audit.BySection {
		t.Fatalf("audit = %+v, want headings %q", audit, want)
	}
	if len(audit.Problems) != 0 || audit.Finished {
		t.Fatalf("a fresh skeleton has problems %q, finished %v", audit.Problems, audit.Finished)
	}
	fm, body := frontmatterOf(t, root, rel)
	if _, ok := fm["tells"]; ok || strings.Contains(body, "## Tools") || strings.Contains(body, "## Checked and deliberate") {
		t.Fatalf("the code audit's parts reached a custom audit:\n%s", text)
	}
	if !strings.Contains(body, "\n# Screens\n") || strings.Contains(body, sectionsPlaceholder) {
		t.Fatalf("body:\n%s", body)
	}

	filled := regexp.MustCompile(`(?m)^> .*$`).ReplaceAllString(text, "None.")
	if audit := status.ReadAudit(filled); !audit.Finished || len(audit.Problems) != 0 {
		t.Fatalf("a filled skeleton = %+v, want it finished", audit)
	}
}

// Catches an empty fields key left behind when the caller asked for none.
func TestCreateLeavesOutFieldsNobodyAskedFor(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	rel, err := createSectioned(root, []string{"Menus"}, []string{})
	if err != nil {
		t.Fatal(err)
	}
	if fm, _ := frontmatterOf(t, root, rel); fm["fields"] != nil || len(fm) != 8 {
		t.Fatalf("frontmatter = %v", fm)
	}
}

// Catches a bad request writing a file, or falling back to the code audit.
func TestCreateRefusesNamesAnAuditCannotUse(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	for _, tc := range []struct {
		name    string
		request Request
		want    error
		says    string
	}{
		{"sections for a plan", Request{Kind: "plan", Sections: []string{"Menus"}}, ErrSectionsKind, ""},
		{"fields alone", Request{Kind: "audit", Fields: []string{"Expected"}}, ErrFieldsWithoutSections, ""},
		{"no sections", Request{Kind: "audit", Sections: []string{}}, ErrNoSections, ""},
		{"the summary", Request{Kind: "audit", Sections: []string{"summary"}}, ErrAuditNames, `"summary" cannot be a section for findings.`},
		{"a repeated name", Request{Kind: "audit", Sections: []string{"Menus", "menus"}}, ErrAuditNames, `"menus" is listed more than once in "sections:".`},
		{"a blank name", Request{Kind: "audit", Sections: []string{"Menus", " "}}, ErrAuditNames, `"sections:" holds a blank name.`},
		{"a name on two lines", Request{Kind: "audit", Sections: []string{"Menus\nTabs"}}, ErrAuditNames, "holds a name with a line break"},
		{"a bad field", Request{Kind: "audit", Sections: []string{"Menus"}, Fields: []string{"Triage"}}, ErrAuditNames, `"Triage" cannot be a custom field`},
	} {
		t.Run(tc.name, func(t *testing.T) {
			tc.request.Title = "Screens"
			_, err := CreateWithTemplates(root, tc.request, now, prompts.Template)
			if !errors.Is(err, tc.want) || !strings.Contains(err.Error(), tc.says) {
				t.Fatalf("err = %v, want %v saying %q", err, tc.want, tc.says)
			}
			if _, err := os.Stat(sessionpaths.Thoughts(root)); !errors.Is(err, os.ErrNotExist) {
				t.Fatalf("a refused audit left thoughts behind: %v", err)
			}
		})
	}
}

// Catches the new arguments changing what a plain audit call writes.
func TestAPlainAuditStillSelectsEveryTell(t *testing.T) {
	fixedAuthor(t, "Kieran")
	root := newSession(t)
	rel, err := Create(root, "audit", "Repo tells", now)
	if err != nil {
		t.Fatal(err)
	}
	b, err := os.ReadFile(filepath.Join(root, rel))
	if err != nil {
		t.Fatal(err)
	}
	template, err := prompts.Template("audit")
	if err != nil {
		t.Fatal(err)
	}
	_, body, _ := markdown.Split(string(b))
	_, skeleton, _ := markdown.Split(string(template))
	if want := strings.ReplaceAll(skeleton, titlePlaceholder, "Repo tells"); body != want {
		t.Errorf("body = %q, want the template's own", body)
	}
	audit := status.ReadAudit(string(b))
	if len(audit.Headings) != len(prompts.AuditTells()) || audit.BySection || len(audit.Problems) != 0 {
		t.Fatalf("audit = %+v, want every tell and no sections", audit)
	}
}
