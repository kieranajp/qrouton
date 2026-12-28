package prompts

import (
	"context"
	"errors"
	"io/fs"
	"os"
	"path/filepath"
	"regexp"
	"slices"
	"strings"
	"testing"
	"testing/fstest"

	"github.com/kieranajp/qrouton/internal/markdown"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

func TestAuditConsumersExpandTheSameCanonicalJudgmentPolicy(t *testing.T) {
	policy, err := embedded.ReadFile("audit-policy.md")
	if err != nil {
		t.Fatal(err)
	}
	loader := NewEmbeddedLoader()
	checker, err := loader.Load(context.Background(), "agents/audit-checker")
	if err != nil {
		t.Fatal(err)
	}
	audit, err := loader.Load(context.Background(), "skills/qrouton-audit")
	if err != nil {
		t.Fatal(err)
	}
	shape := ""
	for _, file := range audit.Files {
		if file.Path == "references/audit-shape.md" {
			shape = string(file.Content)
		}
	}
	for name, consumer := range map[string]string{"checker": string(checker.Content), "shape": shape} {
		if !strings.Contains(consumer, strings.TrimSpace(string(policy))) || strings.Contains(consumer, "{{audit-") {
			t.Fatalf("%s did not expand the canonical audit policy", name)
		}
	}
	// Catches a placeholder left in either audit skeleton.
	for _, name := range []string{"audit", AuditSectionsTemplate} {
		template, err := Template(name)
		if err != nil || strings.Contains(string(template), "{{") {
			t.Fatalf("unexpanded %s template: %s, %v", name, template, err)
		}
	}
}

// embeddedPromptIDs is every prompt the binary carries, in the order List sorts
// them. Naming them is what makes an addition or a loss legible in the failure.
var embeddedPromptIDs = []string{
	"agents/audit-checker",
	"agents/audit-verifier",
	"agents/code-reviewer",
	"agents/codebase-researcher",
	"agents/external-researcher",
	"agents/pattern-finder",
	"agents/qrouton-audit-lead",
	"agents/qrouton-implementation-lead",
	"agents/qrouton-planning-lead",
	"agents/qrouton-research-lead",
	"agents/test-verifier",
	"agents/thoughts-researcher",
	"assistant",
	"orchestrator",
	"skills/qrouton-audit",
	"skills/qrouton-development",
	"skills/qrouton-evals",
	"skills/qrouton-implement",
	"skills/qrouton-plan",
	"skills/qrouton-questions",
	"skills/qrouton-research",
	"skills/qrouton-review",
	"skills/qrouton-slides",
	"skills/qrouton-spec",
	"skills/qrouton-todo",
}

func TestQroutonSkillsAreNarrowSoloEntrypoints(t *testing.T) {
	cases := []struct {
		name              string
		descriptionClaims []string
		bodyClaims        []string
	}{
		{
			name:              "qrouton-development",
			descriptionClaims: []string{"Implement or debug qrouton's", "Do not use for operating qrouton on an unrelated project"},
			bodyClaims:        []string{"nearest `AGENTS.md`", "src/lib/bridge/generated.js", "`prompts/`", "npm run test:unit", "npm run test:browser", "make check", "do not infer that a release path runs"},
		},
		{
			name:              "qrouton-evals",
			descriptionClaims: []string{"eval/", "internal/evalharness/", "cmd/qrouton-eval/", "Do not use for ordinary application or unit-test work"},
			bodyClaims:        []string{"`eval/README.md`", "`prompts.Stamp`", "`session.Manifest`", "--no-judge", "QROUTON_EVAL_SMOKE=1", "opt-in and do not run in CI"},
		},
		{
			name:              "qrouton-review",
			descriptionClaims: []string{"pre-merge diff review", "Do not use to implement"},
			bodyClaims:        []string{"review read-only", "generated-source ownership", "launch/eval parity", "make check", "UI, platform, authenticated eval"},
		},
	}

	loader := NewEmbeddedLoader()
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			prompt, err := loader.Load(context.Background(), ID(skillIDPrefix+tc.name))
			if err != nil {
				t.Fatal(err)
			}
			if len(prompt.Files) != 0 {
				t.Fatalf("solo skill ships supporting files: %#v", prompt.Files)
			}
			name, description, body := skillParts(t, string(prompt.Content))
			if name != tc.name {
				t.Fatalf("skill name = %q", name)
			}
			if strings.TrimSpace(description) == "" {
				t.Fatal("skill description is empty")
			}
			for _, claim := range tc.descriptionClaims {
				if !strings.Contains(description, claim) {
					t.Errorf("description is missing discovery boundary %q", claim)
				}
			}
			for _, claim := range tc.bodyClaims {
				if !strings.Contains(body, claim) {
					t.Errorf("body is missing verified routing claim %q", claim)
				}
			}
			for _, unsupported := range []string{"CI runs authenticated evals", "release runs make check", "comment checks decide comment quality", "GOCACHE="} {
				if strings.Contains(strings.ToLower(body), strings.ToLower(unsupported)) {
					t.Errorf("body makes unsupported claim %q", unsupported)
				}
			}
		})
	}
}

// Codex will not follow a symlinked SKILL.md, only a symlinked skill folder, so
// each skill links once at its folder rather than once per file inside it.
func TestQroutonSkillsStampIntoBothDiscoveryTrees(t *testing.T) {
	dir := t.TempDir()
	if err := Stamp(context.Background(), dir, NewEmbeddedLoader(), OrchestratorAsset); err != nil {
		t.Fatal(err)
	}
	var skills []string
	for _, id := range embeddedPromptIDs {
		if name, ok := strings.CutPrefix(id, skillIDPrefix); ok {
			skills = append(skills, name)
		}
	}
	for _, root := range []string{claudeSkillsDir, agentsSkillsDir} {
		for _, name := range skills {
			skillLink := filepath.Join(dir, root, skillsDirName, name)
			info, err := os.Lstat(skillLink)
			if err != nil || info.Mode()&os.ModeSymlink == 0 {
				t.Fatalf("%s is not a stamped discovery link: %v", skillLink, err)
			}
			content, err := os.ReadFile(filepath.Join(skillLink, skillFileName))
			if err != nil {
				t.Fatal(err)
			}
			if !strings.Contains(string(content), "name: "+name) || !strings.Contains(string(content), MarkerText) {
				t.Fatalf("%s does not resolve to marked skill content:\n%s", skillLink, content)
			}
		}

		reference := filepath.Join(dir, root, skillsDirName, "qrouton-plan", "references", "plan-shape.md")
		content, err := os.ReadFile(reference)
		if err != nil {
			t.Fatalf("%s does not resolve through the skill folder link: %v", reference, err)
		}
		if !strings.Contains(string(content), "### Verify") {
			t.Fatalf("%s did not resolve to the plan shape reference:\n%s", reference, content)
		}
	}
}

// A session stamped before skills linked at the folder carries a real directory
// of file links where the folder link now belongs. Stamping over it has to
// replace it, since every session that predates the change starts in that shape.
func TestStampReplacesPerFileSkillDirectory(t *testing.T) {
	dir := t.TempDir()
	const name = "qrouton-plan"
	canonicalSkill := filepath.Join(sessionpaths.CanonicalPrompts(dir), skillsDirName, name)

	for _, root := range []string{claudeSkillsDir, agentsSkillsDir} {
		stale := filepath.Join(dir, root, skillsDirName, name)
		if err := os.MkdirAll(filepath.Join(stale, "references"), dirMode); err != nil {
			t.Fatal(err)
		}
		for _, file := range []string{skillFileName, filepath.Join("references", "plan-shape.md")} {
			link := filepath.Join(stale, file)
			relative, err := filepath.Rel(filepath.Dir(link), filepath.Join(canonicalSkill, file))
			if err != nil {
				t.Fatal(err)
			}
			if err := os.Symlink(relative, link); err != nil {
				t.Fatal(err)
			}
		}
	}

	if err := Stamp(context.Background(), dir, NewEmbeddedLoader(), OrchestratorAsset); err != nil {
		t.Fatal(err)
	}

	for _, root := range []string{claudeSkillsDir, agentsSkillsDir} {
		skillLink := filepath.Join(dir, root, skillsDirName, name)
		info, err := os.Lstat(skillLink)
		if err != nil || info.Mode()&os.ModeSymlink == 0 {
			t.Fatalf("%s is not a stamped folder link: %v", skillLink, err)
		}
		content, err := os.ReadFile(filepath.Join(skillLink, skillFileName))
		if err != nil {
			t.Fatal(err)
		}
		if !strings.Contains(string(content), "name: "+name) {
			t.Fatalf("%s does not resolve to the skill:\n%s", skillLink, content)
		}
	}
}

// A qrouton old enough to link skills per file removes SKILL.md through the
// folder link, which unlinks the canonical file and leaves a symlink in its
// place. Stamping again has to restore the file rather than write through it.
func TestStampRestoresCanonicalAssetReplacedByALink(t *testing.T) {
	dir := t.TempDir()
	if err := Stamp(context.Background(), dir, NewEmbeddedLoader(), OrchestratorAsset); err != nil {
		t.Fatal(err)
	}
	canonical := filepath.Join(sessionpaths.CanonicalPrompts(dir), skillsDirName, "qrouton-plan", skillFileName)
	if err := os.Remove(canonical); err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(filepath.Join("..", "..", "..", "gone", skillFileName), canonical); err != nil {
		t.Fatal(err)
	}

	if err := Stamp(context.Background(), dir, NewEmbeddedLoader(), OrchestratorAsset); err != nil {
		t.Fatal(err)
	}
	info, err := os.Lstat(canonical)
	if err != nil || info.Mode()&os.ModeSymlink != 0 {
		t.Fatalf("%s is still a link: %v", canonical, err)
	}
	content, err := os.ReadFile(canonical)
	if err != nil || !strings.Contains(string(content), "name: qrouton-plan") {
		t.Fatalf("canonical skill was not restored: %v", err)
	}
}

// Replacing a stale directory must not become a licence to delete a directory
// the user owns, whatever its name.
func TestStampRefusesSkillDirectoryHoldingUserContent(t *testing.T) {
	dir := t.TempDir()
	mine := filepath.Join(dir, claudeSkillsDir, skillsDirName, "qrouton-plan")
	if err := os.MkdirAll(mine, dirMode); err != nil {
		t.Fatal(err)
	}
	authored := filepath.Join(mine, skillFileName)
	if err := os.WriteFile(authored, []byte("my own skill"), fileMode); err != nil {
		t.Fatal(err)
	}

	err := Stamp(context.Background(), dir, NewEmbeddedLoader(), OrchestratorAsset)
	if !errors.Is(err, ErrUserOwnedAsset) {
		t.Fatalf("Stamp over a user-owned skill directory = %v", err)
	}
	content, err := os.ReadFile(authored)
	if err != nil || string(content) != "my own skill" {
		t.Fatalf("the user's own skill did not survive: %q %v", content, err)
	}
}

// A stale per-file skill directory holding our symlinks alongside one file the
// user added is neither of the pure cases stampedTree distinguishes: it must
// still refuse, since only every file being ours makes the directory ours.
func TestStampRefusesSkillDirectoryHoldingMixedContent(t *testing.T) {
	dir := t.TempDir()
	const name = "qrouton-plan"
	canonicalSkill := filepath.Join(sessionpaths.CanonicalPrompts(dir), skillsDirName, name)

	stale := filepath.Join(dir, claudeSkillsDir, skillsDirName, name)
	if err := os.MkdirAll(stale, dirMode); err != nil {
		t.Fatal(err)
	}
	link := filepath.Join(stale, skillFileName)
	relative, err := filepath.Rel(filepath.Dir(link), filepath.Join(canonicalSkill, skillFileName))
	if err != nil {
		t.Fatal(err)
	}
	if err := os.Symlink(relative, link); err != nil {
		t.Fatal(err)
	}
	authored := filepath.Join(stale, "notes.md")
	if err := os.WriteFile(authored, []byte("my own notes"), fileMode); err != nil {
		t.Fatal(err)
	}

	err = Stamp(context.Background(), dir, NewEmbeddedLoader(), OrchestratorAsset)
	if !errors.Is(err, ErrUserOwnedAsset) {
		t.Fatalf("Stamp over a mixed skill directory = %v", err)
	}
	content, err := os.ReadFile(authored)
	if err != nil || string(content) != "my own notes" {
		t.Fatalf("the user's own file did not survive: %q %v", content, err)
	}
}

func skillParts(t *testing.T, content string) (string, string, string) {
	t.Helper()
	if !strings.HasPrefix(content, frontmatterFence) {
		t.Fatal("skill has no frontmatter")
	}
	end := strings.Index(content[len(frontmatterFence):], frontmatterClose)
	if end < 0 {
		t.Fatal("skill frontmatter is unterminated")
	}
	end += len(frontmatterFence)
	fields := map[string]string{}
	for _, line := range strings.Split(content[len(frontmatterFence):end], "\n") {
		key, value, ok := strings.Cut(line, ":")
		if ok {
			fields[strings.TrimSpace(key)] = strings.TrimSpace(value)
		}
	}
	return fields["name"], fields["description"], content[end+len(frontmatterClose):]
}

func TestEmbeddedLoaderAndAgentRendering(t *testing.T) {
	loader := NewEmbeddedLoader()
	prompt, err := loader.Load(context.Background(), ID(agentIDPrefix+"qrouton-research-lead"))
	if err != nil {
		t.Fatal(err)
	}
	assets, err := Render(prompt)
	if err != nil {
		t.Fatal(err)
	}
	if len(assets) != 3 || assets[0].Path != ".claude/agents/qrouton-research-lead.md" || assets[1].Path != ".codex/agents/qrouton-research-lead.toml" || assets[2].Path != ".agents/agents/qrouton-research-lead/agent.md" {
		t.Fatalf("rendered assets = %#v", assets)
	}
	if !strings.Contains(string(assets[1].Content), `sandbox_mode = "workspace-write"`) || !strings.Contains(string(assets[1].Content), "Investigate the repositories read-only") {
		t.Fatalf("Codex rendering missing metadata or instructions:\n%s", assets[1].Content)
	}
	all, err := loader.List(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	ids := make([]string, len(all))
	for i, p := range all {
		ids[i] = string(p.ID)
	}
	if !slices.Equal(ids, embeddedPromptIDs) {
		t.Fatalf("embedded prompts = %#v, want %#v", ids, embeddedPromptIDs)
	}
}

func TestSubagentChoiceExpandedForDelegatingPrompts(t *testing.T) {
	loader := NewEmbeddedLoader()
	ids := []ID{
		Orchestrator,
		Assistant,
		ID(agentIDPrefix + "qrouton-implementation-lead"),
		ID(agentIDPrefix + "qrouton-planning-lead"),
		ID(agentIDPrefix + "qrouton-research-lead"),
		ID(agentIDPrefix + "qrouton-audit-lead"),
	}
	for _, id := range ids {
		prompt, err := loader.Load(context.Background(), id)
		if err != nil {
			t.Fatal(err)
		}
		content := string(prompt.Content)
		if !strings.Contains(content, "Default to the efficient tier (to keep fan-out costs from ballooning)") {
			t.Errorf("prompt %q missing subagent choice guidance", id)
		}
		if strings.Contains(content, subagentChoicePlaceholder) {
			t.Errorf("prompt %q retained subagent choice placeholder", id)
		}
	}
}

func TestImplementationPromptsCarryPhaseAuthorizationBoundary(t *testing.T) {
	loader := NewEmbeddedLoader()
	checks := map[ID][]string{
		Orchestrator: {
			"ordinary request to implement the plan authorizes its first incomplete phase",
			"Do not immediately resume or replace the lead yourself",
			"complete the whole plan, all phases, or run it in one shot",
		},
		ID(skillIDPrefix + "qrouton-implement"): {
			"whether the user authorized the first incomplete phase or the whole plan",
			"The orchestrator presents its outcome and waits for explicit authorization",
		},
		ID(agentIDPrefix + "qrouton-implementation-lead"): {
			"Unless it says the user authorized the whole plan, complete only the first incomplete phase",
			"Do not ask the user for authorization yourself",
		},
	}
	for id, phrases := range checks {
		prompt, err := loader.Load(context.Background(), id)
		if err != nil {
			t.Fatal(err)
		}
		for _, phrase := range phrases {
			if !strings.Contains(string(prompt.Content), phrase) {
				t.Errorf("prompt %q is missing phase boundary %q", id, phrase)
			}
		}
	}
}

// Both modes drive the same workbench, so the description of it is one text.
// What differs is escalation: only the assistant has the tool, and only its
// prompt may say so.
func TestWorkspaceWindowsSharedByBothModePrompts(t *testing.T) {
	loader := NewEmbeddedLoader()
	rendered := map[ID]string{}
	for _, id := range []ID{Orchestrator, Assistant} {
		prompt, err := loader.Load(context.Background(), id)
		if err != nil {
			t.Fatal(err)
		}
		content := string(prompt.Content)
		if !strings.Contains(content, "## The workspace windows") {
			t.Errorf("prompt %q does not describe the workspace windows", id)
		}
		rendered[id] = content
	}

	shared, err := fs.ReadFile(embedded, workspaceWindowsFileName)
	if err != nil {
		t.Fatal(err)
	}
	for id, content := range rendered {
		if !strings.Contains(content, string(shared)) {
			t.Errorf("prompt %q carries its own copy of the workspace windows section", id)
		}
		for _, guidance := range []string{
			"begins in the background",
			"`foreground: true`",
			"never takes the keyboard",
			"automatically selects `thoughts/` artifacts",
			"waiting marker",
			"`open_assets`",
			"`focus_asset(name, index)`",
			"`thoughts/assets/` on demand",
			"MP4 or MOV videos",
			"simulator captures and recordings",
			"including duplicates",
			"defaults to the background even under `thoughts/`",
			"reset the current asset to 1",
			"Human thumbnail selection updates the same state",
			"Continue to use `open_file` for Markdown decks",
		} {
			if !strings.Contains(content, guidance) {
				t.Errorf("prompt %q is missing window attention guidance %q", id, guidance)
			}
		}
	}

	if strings.Contains(rendered[Orchestrator], "escalat") {
		t.Error("the orchestrator prompt offers escalation, which is the assistant's alone")
	}
	if !strings.Contains(rendered[Assistant], "`escalate`") {
		t.Error("the assistant prompt does not name the escalate tool")
	}
}

// Any surviving brace pair is a partial that did not expand — including one a
// partial itself named, which a single expansion pass cannot reach. Every
// embedded prompt is checked, and every file a skill ships with it, because a
// passage that stops expanding leaves the prompt set without a sound.
func TestNoEmbeddedPromptShipsAnUnexpandedPartial(t *testing.T) {
	loaded, err := NewEmbeddedLoader().List(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	for _, prompt := range loaded {
		files := append([]PromptFile{{Path: "its entry file", Content: prompt.Content}}, prompt.Files...)
		for _, file := range files {
			content := string(file.Content)
			if i := strings.Index(content, "{{"); i >= 0 {
				t.Errorf("prompt %q ships an unexpanded partial in %s: %.32q", prompt.ID, file.Path, content[i:])
			}
		}
	}
}

// Where each partial is expected, named rather than derived, so a prompt that
// quietly drops one fails here instead of losing the passage in silence.
var (
	artifactDisciplineHomes = []ID{
		ID(agentIDPrefix + "qrouton-research-lead"),
		ID(agentIDPrefix + "qrouton-audit-lead"),
		ID(skillIDPrefix + "qrouton-audit"),
		ID(agentIDPrefix + "qrouton-planning-lead"),
		ID(agentIDPrefix + "qrouton-implementation-lead"),
		ID(skillIDPrefix + "qrouton-questions"),
		ID(skillIDPrefix + "qrouton-research"),
		ID(skillIDPrefix + "qrouton-spec"),
		ID(skillIDPrefix + "qrouton-plan"),
	}

	evidenceDisciplineHomes = []ID{
		ID(agentIDPrefix + "audit-checker"),
		ID(agentIDPrefix + "audit-verifier"),
		ID(agentIDPrefix + "qrouton-audit-lead"),
		ID(agentIDPrefix + "code-reviewer"),
		ID(agentIDPrefix + "codebase-researcher"),
		ID(agentIDPrefix + "external-researcher"),
		ID(agentIDPrefix + "pattern-finder"),
		ID(agentIDPrefix + "thoughts-researcher"),
		ID(agentIDPrefix + "qrouton-research-lead"),
		ID(agentIDPrefix + "qrouton-planning-lead"),
		ID(skillIDPrefix + "qrouton-research"),
	}

	returnContractHomes = []ID{
		ID(agentIDPrefix + "qrouton-research-lead"),
		ID(agentIDPrefix + "qrouton-audit-lead"),
		ID(agentIDPrefix + "qrouton-planning-lead"),
		ID(agentIDPrefix + "qrouton-implementation-lead"),
		ID(skillIDPrefix + "qrouton-plan"),
		ID(skillIDPrefix + "qrouton-implement"),
	}

	sessionSummaryHomes = []ID{
		ID(skillIDPrefix + "qrouton-audit"),
		ID(skillIDPrefix + "qrouton-research"),
		ID(skillIDPrefix + "qrouton-spec"),
		ID(skillIDPrefix + "qrouton-plan"),
		ID(skillIDPrefix + "qrouton-implement"),
	}

	scratchCopyHomes = []ID{
		ID(agentIDPrefix + "qrouton-audit-lead"),
		ID(agentIDPrefix + "test-verifier"),
	}

	scratchFolderHomes = []ID{
		Orchestrator,
		Assistant,
		ID(agentIDPrefix + ResearchLead),
		ID(agentIDPrefix + AuditLead),
		ID(agentIDPrefix + PlanningLead),
		ID(agentIDPrefix + ImplementationLead),
		ID(agentIDPrefix + "test-verifier"),
		ID(agentIDPrefix + "code-reviewer"),
	}

	fixDisciplineHomes = []ID{
		ID(agentIDPrefix + "audit-checker"),
		ID(agentIDPrefix + "qrouton-implementation-lead"),
	}

	fixDisciplineReferenceHomes = []referenceHome{
		{ID(skillIDPrefix + "qrouton-audit"), "references/audit-shape.md"},
		{ID(skillIDPrefix + "qrouton-plan"), "references/plan-shape.md"},
	}

	runTableHomes = []ID{
		ID(agentIDPrefix + "audit-verifier"),
	}

	runTableReferenceHomes = []referenceHome{
		{ID(skillIDPrefix + "qrouton-audit"), "references/test-runs.md"},
	}

	triageLineReferenceHomes = []referenceHome{
		{ID(skillIDPrefix + "qrouton-audit"), "references/audit-shape.md"},
		{ID(skillIDPrefix + "qrouton-audit"), "references/custom-audit-shape.md"},
	}

	todoBarHomes = []ID{
		ID(skillIDPrefix + "qrouton-todo"),
		ID(agentIDPrefix + "qrouton-planning-lead"),
		ID(agentIDPrefix + "qrouton-implementation-lead"),
	}
)

// A reference home is one file a skill ships beside its entry file.
type referenceHome struct {
	skill ID
	path  string
}

// A partial is one text with several homes. Each home has to carry it word for
// word: a prompt that grows its own paraphrase drifts from the others silently,
// which is the thing the partials exist to prevent.
func TestPartialsReachEveryHomeVerbatim(t *testing.T) {
	homes := map[string][]ID{
		artifactDisciplineFileName: artifactDisciplineHomes,
		evidenceDisciplineFileName: evidenceDisciplineHomes,
		returnContractFileName:     returnContractHomes,
		sessionSummaryFileName:     sessionSummaryHomes,
		scratchCopyFileName:        scratchCopyHomes,
		scratchFolderFileName:      scratchFolderHomes,
		fixDisciplineFileName:      fixDisciplineHomes,
		runTableFileName:           runTableHomes,
		todoBarFileName:            todoBarHomes,
	}
	referenceHomes := map[string][]referenceHome{
		fixDisciplineFileName: fixDisciplineReferenceHomes,
		runTableFileName:      runTableReferenceHomes,
		triageLineFileName:    triageLineReferenceHomes,
	}
	loader := NewEmbeddedLoader()
	for name, ids := range homes {
		partial, err := NewFSLoader(embedded).read(name)
		if err != nil {
			t.Fatal(err)
		}
		for _, id := range ids {
			prompt, err := loader.Load(context.Background(), id)
			if err != nil {
				t.Fatal(err)
			}
			if !strings.Contains(string(prompt.Content), string(partial)) {
				t.Errorf("prompt %q does not carry %s verbatim", id, name)
			}
		}
	}
	for name, refs := range referenceHomes {
		partial, err := fs.ReadFile(embedded, name)
		if err != nil {
			t.Fatal(err)
		}
		for _, ref := range refs {
			prompt, err := loader.Load(context.Background(), ref.skill)
			if err != nil {
				t.Fatal(err)
			}
			i := slices.IndexFunc(prompt.Files, func(file PromptFile) bool { return file.Path == ref.path })
			if i < 0 {
				t.Errorf("skill %q ships no %s", ref.skill, ref.path)
			} else if !strings.Contains(string(prompt.Files[i].Content), string(partial)) {
				t.Errorf("%s in %q does not carry %s verbatim", ref.path, ref.skill, name)
			}
		}
	}
}

// Catches a copy rule that loses a part keeping a run out of the checkout: the
// temporary copy without links or git data, or the before-and-after status check.
func TestTheScratchCopyKeepsRunsOutOfTheCheckout(t *testing.T) {
	partial, err := fs.ReadFile(embedded, scratchCopyFileName)
	if err != nil {
		t.Fatal(err)
	}
	for _, phrase := range []string{"`mktemp -d \"<scratch>/copy.XXXXXX\"`", "`mktemp -d \"<scratch>/originals.XXXXXX\"`", "hard links", "--exclude=/.git", "Run no git command", "--no-optional-locks", "`git status --porcelain`", "the checkout you were given", "names the checkout as a destination"} {
		if !strings.Contains(string(partial), phrase) {
			t.Errorf("%s does not carry %q", scratchCopyFileName, phrase)
		}
	}
}

// Catches a scratch rule that loses the folder, its precedence over the runner's
// own directory, or a limit that keeps the work deletable and off the original.
func TestTheScratchFolderRuleKeepsItsParts(t *testing.T) {
	partial, err := fs.ReadFile(embedded, scratchFolderFileName)
	if err != nil {
		t.Fatal(err)
	}
	for _, phrase := range []string{"`.qrouton/scratch/`", "This rule replaces that instruction", "absolute path", "Make your own new directory", "Never move `GOMODCACHE`", "Leave `.git` out", "Delete your directory"} {
		if !strings.Contains(string(partial), phrase) {
			t.Errorf("%s does not carry %q", scratchFolderFileName, phrase)
		}
	}
}

// Catches a run rule dropped from the one text the lead writes the run table
// by and the verifier checks it against.
func TestRunTablePartialCarriesItsRules(t *testing.T) {
	partial, err := fs.ReadFile(embedded, runTableFileName)
	if err != nil {
		t.Fatal(err)
	}
	for _, phrase := range []string{"one row per attempted run", "failed to start", "A baseline's change is `none`", "anchored", "exactly 120 seconds", "and no other word", "exactly one test ran", "`run-<n>.txt`", "`Checkout status: unchanged`"} {
		if !strings.Contains(string(partial), phrase) {
			t.Errorf("%s does not carry %q", runTableFileName, phrase)
		}
	}
}

// Catches the todo bar losing a never-list entry or its push of decisions out of
// the todo document, which is how sessions pile up items nobody will act on.
func TestTodoBarKeepsTodosToConcreteActions(t *testing.T) {
	partial, err := fs.ReadFile(embedded, todoBarFileName)
	if err != nil {
		t.Fatal(err)
	}
	for _, phrase := range []string{"merge a named pull request", "a decision or judgement call", "a conversation with someone else", "a speculative follow-up", "anything an agent can do or check itself", "already covers", "split into several items", "never in the todo document", "When in doubt, leave it out"} {
		if !strings.Contains(string(partial), phrase) {
			t.Errorf("%s does not carry %q", todoBarFileName, phrase)
		}
	}
}

func TestRestampingPreservesSessionBrief(t *testing.T) {
	dir := t.TempDir()
	loader := NewEmbeddedLoader()
	stamp := func() {
		t.Helper()
		if err := Stamp(context.Background(), dir, loader, OrchestratorAsset); err != nil {
			t.Fatal(err)
		}
	}
	stamp()
	path := sessionpaths.Brief(dir)
	const correction = "Use the readiness probe's existing contract."
	if err := os.WriteFile(path, []byte(correction), 0o600); err != nil {
		t.Fatal(err)
	}
	stamp()
	if got, err := os.ReadFile(path); err != nil || string(got) != correction {
		t.Fatalf("brief after restart = %q, %v", got, err)
	}
}

func TestSessionBriefInstructionsUseTheSessionPath(t *testing.T) {
	loader := NewEmbeddedLoader()
	for _, id := range []ID{Orchestrator, ID(agentIDPrefix + ResearchLead)} {
		prompt, err := loader.Load(context.Background(), id)
		if err != nil {
			t.Fatal(err)
		}
		if !strings.Contains(string(prompt.Content), filepath.ToSlash(sessionpaths.Brief(""))) {
			t.Errorf("%s lost its brief instructions", id)
		}
	}
	orchestrator, err := loader.Load(context.Background(), Orchestrator)
	if err != nil {
		t.Fatal(err)
	}
	content := string(orchestrator.Content)
	for _, phrase := range []string{
		"under 150 words",
		"Rewrite in place rather than appending a running log",
		"Drop finished milestones",
		"It never grants permission",
	} {
		if !strings.Contains(content, phrase) {
			t.Errorf("orchestrator brief instructions missing %q", phrase)
		}
	}
}

// One expansion pass reaches a placeholder a partial names only if the map
// happens to hand out the outer partial first, and map order is random. So the
// flatness is the invariant, asserted where it is cheap and deterministic
// rather than left to the corpus-wide guard to catch on a lucky run.
func TestPartialsHoldNoPlaceholderOfTheirOwn(t *testing.T) {
	for placeholder, name := range partials {
		content, err := fs.ReadFile(embedded, name)
		if err != nil {
			t.Fatal(err)
		}
		text := string(content)
		for figure := range figures {
			text = strings.ReplaceAll(text, figure, "")
		}
		if i := strings.Index(text, "{{"); i >= 0 {
			t.Errorf("%s (%s) names a partial of its own: %.32q", name, placeholder, text[i:])
		}
	}
}

// The artifact lengths are calibration, not a limit, and a figure restated in a
// second prompt is a figure that will disagree with the first one. Each figure
// is checked, because moving one and leaving another behind is the likelier
// mistake than restating them all.
func TestTheArtifactLengthsAreStatedOnce(t *testing.T) {
	for _, figure := range []string{"400 lines", "80 lines of framing", "60–80", "450 lines", "200–250"} {
		var carriers []string
		err := fs.WalkDir(embedded, ".", func(path string, entry fs.DirEntry, walkErr error) error {
			if walkErr != nil || entry.IsDir() || !strings.HasSuffix(path, promptFileExt) {
				return walkErr
			}
			content, err := fs.ReadFile(embedded, path)
			if err != nil {
				return err
			}
			if strings.Contains(string(content), figure) {
				carriers = append(carriers, path)
			}
			return nil
		})
		if err != nil {
			t.Fatal(err)
		}
		if !slices.Equal(carriers, []string{artifactDisciplineFileName}) {
			t.Errorf("%q is stated in %v, want only %s", figure, carriers, artifactDisciplineFileName)
		}
	}
}

// return-contract names four slots and defers their contents to the prompt it
// lands in, so a home that loses its list ships a contract pointing at nothing.
func TestEveryReturnContractHomeNamesItsFourSlots(t *testing.T) {
	loader := NewEmbeddedLoader()
	for _, id := range returnContractHomes {
		prompt, err := loader.Load(context.Background(), id)
		if err != nil {
			t.Fatal(err)
		}
		content := string(prompt.Content)
		for _, slot := range []string{"- what happened:", "- where the work lives:", "- how you checked it:", "- what stays unresolved:"} {
			if !strings.Contains(content, slot) {
				t.Errorf("prompt %q carries the return contract without %q", id, slot)
			}
		}
	}
}

// A skill is a folder: a short entry file and the references it defers detail
// to. Nothing forces a skill that needs only one file to grow a second.
func TestASkillFolderShipsItsReferencesAndASoloSkillStaysSolo(t *testing.T) {
	loader := NewFSLoader(fstest.MapFS{
		"skills/solo/SKILL.md":                 {Data: []byte("---\nname: solo\n---\n\nAll of it, here.\n")},
		"skills/folder/SKILL.md":               {Data: []byte("---\nname: folder\n---\n\nSee references/detail.md.\n")},
		"skills/folder/references/detail.md":   {Data: []byte("# Detail\n")},
		"skills/folder/references/_partial.md": {Data: []byte("# Partial\n")},
		"skills/folder/scripts/run.py":         {Data: []byte("print(\"hi\")\n")},
		"skills/folder/.DS_Store":              {Data: []byte("junk")},
		"skills/folder/.git/config":            {Data: []byte("junk")},
	})
	ctx := context.Background()

	solo, err := loader.Load(ctx, ID("skills/solo"))
	if err != nil {
		t.Fatal(err)
	}
	if len(solo.Files) != 0 {
		t.Fatalf("a single-file skill carries %#v", solo.Files)
	}
	assets, err := Render(solo)
	if err != nil {
		t.Fatal(err)
	}
	if len(assets) != 1 || assets[0].Path != "skills/solo/SKILL.md" {
		t.Fatalf("rendered assets = %#v", assets)
	}

	folder, err := loader.Load(ctx, ID("skills/folder"))
	if err != nil {
		t.Fatal(err)
	}
	assets, err = Render(folder)
	if err != nil {
		t.Fatal(err)
	}
	var paths []string
	for _, asset := range assets {
		paths = append(paths, asset.Path)
	}
	want := []string{
		"skills/folder/SKILL.md",
		"skills/folder/references/_partial.md",
		"skills/folder/references/detail.md",
		"skills/folder/scripts/run.py",
	}
	if strings.Join(paths, ",") != strings.Join(want, ",") {
		t.Fatalf("rendered paths = %v, want %v", paths, want)
	}

	// The whole folder reaches the runner discovery tree, and only the formats
	// whose comment syntax we know carry the generated-by marker. Nothing hidden
	// goes with it.
	dir := t.TempDir()
	if err := Stamp(ctx, dir, loader, OrchestratorAsset); err != nil {
		t.Fatal(err)
	}
	for _, root := range []string{claudeSkillsDir, agentsSkillsDir} {
		skillLink := filepath.Join(dir, root, skillsDirName, "folder")
		info, err := os.Lstat(skillLink)
		if err != nil || info.Mode()&os.ModeSymlink == 0 {
			t.Fatalf("%s is not a symlink: %v", skillLink, err)
		}
		reference := filepath.Join(skillLink, "references", "detail.md")
		content, err := os.ReadFile(reference)
		if err != nil {
			t.Fatal(err)
		}
		if !strings.HasPrefix(string(content), MarkerText) {
			t.Fatalf("%s missing the generated-by marker:\n%s", reference, content)
		}
		script, err := os.ReadFile(filepath.Join(dir, root, skillsDirName, "folder", "scripts", "run.py"))
		if err != nil {
			t.Fatal(err)
		}
		if string(script) != "print(\"hi\")\n" {
			t.Fatalf("a script was marked as if it were markdown:\n%s", script)
		}
		if _, err := os.Stat(filepath.Join(dir, root, skillsDirName, "solo", "references")); !os.IsNotExist(err) {
			t.Fatalf("a single-file skill grew a references directory: %v", err)
		}
		if _, err := os.Stat(filepath.Join(dir, root, skillsDirName, "folder", ".DS_Store")); !os.IsNotExist(err) {
			t.Fatalf("a hidden file was stamped as part of the skill: %v", err)
		}
	}
}

// The plan template lives in the plan skill's own reference file, so SKILL.md
// stays short enough to skim.
func TestPlanSkillDefersItsTemplateToAReference(t *testing.T) {
	prompt, err := NewEmbeddedLoader().Load(context.Background(), ID(skillIDPrefix+"qrouton-plan"))
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(prompt.Content), "### Verify") {
		t.Error("SKILL.md still holds the plan template")
	}
	if !strings.Contains(string(prompt.Content), "references/plan-shape.md") {
		t.Error("SKILL.md does not point at its reference")
	}
	var found bool
	for _, file := range prompt.Files {
		if file.Path == "references/plan-shape.md" && strings.Contains(string(file.Content), "### Verify") {
			found = true
		}
	}
	if !found {
		t.Errorf("the plan skill ships %#v, none of them the template", prompt.Files)
	}
}

func TestSpecSkillDefersItsShapeToAReference(t *testing.T) {
	prompt, err := NewEmbeddedLoader().Load(context.Background(), ID(skillIDPrefix+"qrouton-spec"))
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(prompt.Content), "Answer:") {
		t.Error("SKILL.md still holds the spec template")
	}
	if !strings.Contains(string(prompt.Content), "references/spec-shape.md") {
		t.Error("SKILL.md does not point at its reference")
	}
	var reference string
	for _, file := range prompt.Files {
		if file.Path == "references/spec-shape.md" {
			reference = string(file.Content)
		}
	}
	for _, want := range []string{"## Open questions", "What exists", "What can callers ask", "What do outsiders depend on", "What crosses a boundary", "What is hard to undo", "**Unchanged:**", "### Q1", "Answer:", "Chosen:", "Rejected:"} {
		if !strings.Contains(reference, want) {
			t.Errorf("the spec shape lacks %q", want)
		}
	}
}

// The research document's shape is one file, read by the workbench pane and
// written by the lead, so the skill points at it rather than restating it.
func TestResearchSkillDefersItsShapeToAReference(t *testing.T) {
	prompt, err := NewEmbeddedLoader().Load(context.Background(), ID(skillIDPrefix+"qrouton-research"))
	if err != nil {
		t.Fatal(err)
	}
	headings := []string{"## Summary", "## Open Questions"}
	for _, heading := range headings {
		if strings.Contains(string(prompt.Content), heading) {
			t.Errorf("SKILL.md still holds %q from the research template", heading)
		}
	}
	if !strings.Contains(string(prompt.Content), "references/research-shape.md") {
		t.Error("SKILL.md does not point at its reference")
	}
	var found bool
	for _, file := range prompt.Files {
		if file.Path != "references/research-template.md" {
			continue
		}
		found = true
		for _, heading := range headings {
			if !strings.Contains(string(file.Content), heading) {
				t.Errorf("the research template is missing %q", heading)
			}
		}
	}
	if !found {
		t.Errorf("the research skill ships %#v, none of them the shape", prompt.Files)
	}
}

// With whole folders embedded, a SKILL.md deeper inside a skill is one of that
// skill's files rather than a skill the loader lists twice.
func TestOnlyAFolderDirectlyUnderSkillsIsASkill(t *testing.T) {
	loader := NewFSLoader(fstest.MapFS{
		"skills/demo/SKILL.md":            {Data: []byte("---\nname: demo\n---\n")},
		"skills/demo/references/SKILL.md": {Data: []byte("# Not a skill\n")},
	})
	listed, err := loader.List(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	if len(listed) != 1 || listed[0].ID != ID("skills/demo") {
		t.Fatalf("listed %#v", listed)
	}
	if len(listed[0].Files) != 1 || listed[0].Files[0].Path != "references/SKILL.md" {
		t.Fatalf("the nested file is not the skill's own: %#v", listed[0].Files)
	}
}

// The template is the contract between the step that frames a research document
// and the readers that ask whether it has been answered yet, so read it the way
// they do.
func TestTheResearchTemplateReadsAsAFramedDocument(t *testing.T) {
	prompt, err := NewEmbeddedLoader().Load(context.Background(), ID(skillIDPrefix+"qrouton-research"))
	if err != nil {
		t.Fatal(err)
	}
	var template string
	for _, file := range prompt.Files {
		if file.Path == "references/research-template.md" {
			template = string(file.Content)
		}
	}
	if template == "" {
		t.Fatal("the research skill ships no template")
	}

	sections := markdown.Sections(template)
	if len(sections) != 3 {
		t.Fatalf("the template opens %#v", sections)
	}
	if sections[0].Name != "Summary" || sections[0].State != markdown.SectionAnswered {
		t.Errorf("the pinned summary reads as %#v", sections[0])
	}
	if sections[1].State != markdown.SectionFramed {
		t.Errorf("a question reads as %#v rather than framing awaiting an answer", sections[1])
	}
	if sections[2].Name != "Open Questions" || sections[2].State != markdown.SectionEmpty {
		t.Errorf("the closing section reads as %#v", sections[2])
	}
}

func TestSkillsSendAgentsToCreateArtefactAndNameNoHandBuiltPath(t *testing.T) {
	handBuilt := regexp.MustCompile(`[RSPAT]<n>-`)
	for skill, kind := range map[string]string{
		"qrouton-questions": "research", "qrouton-spec": "spec", "qrouton-plan": "plan", "qrouton-audit": "audit",
		"qrouton-todo": "todo",
	} {
		prompt, err := NewEmbeddedLoader().Load(context.Background(), ID(skillIDPrefix+skill))
		if err != nil {
			t.Fatal(err)
		}
		text := string(prompt.Content)
		if !strings.Contains(text, "`create_artefact`") || !strings.Contains(text, "`kind: "+kind+"`") {
			t.Errorf("%s does not call create_artefact with kind %s", skill, kind)
		}
		if handBuilt.MatchString(text) {
			t.Errorf("%s still builds an artefact path by hand", skill)
		}
	}
	research, err := NewEmbeddedLoader().Load(context.Background(), ID(skillIDPrefix+"qrouton-research"))
	if err != nil {
		t.Fatal(err)
	}
	if handBuilt.MatchString(string(research.Content)) {
		t.Error("qrouton-research still builds an artefact path by hand")
	}
}

// Catches a review that is not about the tells falling through to the research
// rows, or the general row taking a code audit from its own.
func TestTheRoutingTableSendsOtherReviewsToTheAuditSkillAfterCodeAudits(t *testing.T) {
	text, err := fs.ReadFile(embedded, orchestratorFileName)
	if err != nil {
		t.Fatal(err)
	}
	var rows []string
	for _, line := range strings.Split(string(text), "\n") {
		if strings.HasPrefix(line, "| ") {
			rows = append(rows, line)
		}
	}
	code := slices.IndexFunc(rows, func(row string) bool { return strings.Contains(row, "duplicated behaviour") })
	if code < 0 || code+1 >= len(rows) {
		t.Fatal("the routing table has no code-audit row")
	}
	if other := rows[code+1]; !strings.Contains(other, "accept, reject or defer") || !strings.HasSuffix(other, "| `qrouton-audit` |") {
		t.Errorf("the row after the code audit is %s", other)
	}
}

// Catches a fix-stage rule that drops out of its home, or one that leaks into a
// prompt that defers to that home and would then restate it.
func TestFixStagePromptsCarryPrevention(t *testing.T) {
	loader := NewEmbeddedLoader()
	text := func(id ID, path string) string {
		prompt, err := loader.Load(context.Background(), id)
		if err != nil {
			t.Fatal(err)
		}
		if path == "" {
			return string(prompt.Content)
		}
		for _, file := range prompt.Files {
			if file.Path == path {
				return string(file.Content)
			}
		}
		t.Fatalf("%s ships no %s", id, path)
		return ""
	}
	partial, err := fs.ReadFile(embedded, fixDisciplineFileName)
	if err != nil {
		t.Fatal(err)
	}
	lead := text(ID(agentIDPrefix+ImplementationLead), "")
	reviewer := text(ID(agentIDPrefix+"code-reviewer"), "")
	verifier := text(ID(agentIDPrefix+"test-verifier"), "")
	planShape := text(ID(skillIDPrefix+"qrouton-plan"), "references/plan-shape.md")
	for _, rule := range []struct {
		name    string
		phrases []string
		in      map[string]string
	}{
		{"fix order", []string{"named boundary"}, map[string]string{"fix-discipline": string(partial)}},
		{"test claims", []string{"the regression it would catch"}, map[string]string{"fix-discipline": string(partial), "code-reviewer": reviewer}},
		{"break once", []string{"break the guarded code once", "run that test alone"}, map[string]string{"implementation lead": lead, "test-verifier": verifier}},
		{"net lines", []string{"net lines", "shipped code and tests"}, map[string]string{"plan-shape": planShape, "implementation lead": lead}},
		{"pull requests", []string{"pull request description"}, map[string]string{"implementation lead": lead}},
	} {
		for where, content := range rule.in {
			for _, phrase := range rule.phrases {
				if !strings.Contains(content, phrase) {
					t.Errorf("%s: %s does not carry %q", rule.name, where, phrase)
				}
			}
		}
	}

	for _, id := range []ID{ID(agentIDPrefix + PlanningLead), ID(skillIDPrefix + "qrouton-plan"), ID(skillIDPrefix + "qrouton-implement")} {
		for _, phrase := range []string{"net lines", "named boundary", "break the guarded code once"} {
			if strings.Contains(text(id, ""), phrase) {
				t.Errorf("%s restates %q, which its lead or shape owns", id, phrase)
			}
		}
	}
	for _, phrase := range []string{"scratch copy", "mktemp -d"} {
		if strings.Contains(reviewer, phrase) {
			t.Errorf("code-reviewer carries %q, but its sandbox is read-only", phrase)
		}
	}
	if !strings.Contains(reviewer, "Do not edit files or copy the repository.") {
		t.Error("code-reviewer may copy the repository")
	}
	if !readOnlyAgents["code-reviewer"] {
		t.Error("code-reviewer is no longer read-only")
	}
	if !workspaceWriteAgents["test-verifier"] {
		t.Error("test-verifier can no longer write the scratch copy")
	}
}

// Catches a human rollout step sent back to a plan's closing checklist, a lead
// that stops returning human actions, a lost todo duty of the orchestrator, or
// a parent that copies every For you item in without holding it to the bar.
func TestHumanStepsGoToTheTodoDocument(t *testing.T) {
	loader := NewEmbeddedLoader()
	load := func(id ID) (string, []PromptFile) {
		t.Helper()
		prompt, err := loader.Load(context.Background(), id)
		if err != nil {
			t.Fatal(err)
		}
		return string(prompt.Content), prompt.Files
	}

	orchestrator, _ := load(Orchestrator)
	for _, phrase := range []string{"`kind: todo`", "`qrouton-todo`, phase letters"} {
		if !strings.Contains(orchestrator, phrase) {
			t.Errorf("the orchestrator lost %q", phrase)
		}
	}
	for _, row := range strings.Split(orchestrator, "\n") {
		if strings.HasPrefix(row, "|") && strings.Contains(strings.ToLower(row), "todo") {
			t.Errorf("the routing table routes todos: %s", row)
		}
	}

	_, files := load(ID(skillIDPrefix + "qrouton-plan"))
	var shape string
	for _, file := range files {
		if file.Path == "references/plan-shape.md" {
			shape = string(file.Content)
		}
	}
	if !strings.Contains(shape, "todo document") {
		t.Error("the plan shape does not send human-only steps to the todo document")
	}

	for _, id := range []ID{
		ID(agentIDPrefix + "qrouton-planning-lead"),
		ID(agentIDPrefix + "qrouton-implementation-lead"),
		ID(skillIDPrefix + "qrouton-implement"),
		ID(skillIDPrefix + "qrouton-plan"),
	} {
		if text, _ := load(id); !strings.Contains(text, "`For you`") {
			t.Errorf("%s does not carry the For you return", id)
		}
	}

	for _, id := range []ID{Orchestrator, ID(skillIDPrefix + "qrouton-implement"), ID(skillIDPrefix + "qrouton-plan")} {
		if text, _ := load(id); !strings.Contains(text, "that clear the") {
			t.Errorf("%s copies every For you item without holding it to the todo bar", id)
		}
	}
}
