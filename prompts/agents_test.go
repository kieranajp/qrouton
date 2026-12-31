package prompts

import (
	"context"
	"errors"
	"fmt"
	"io/fs"
	"path"
	"slices"
	"strconv"
	"strings"
	"testing"

	"github.com/kieranajp/qrouton/internal/agentevent"
)

const (
	leadNamePrefix = "qrouton-"
	leadNameSuffix = "-lead"
	toolsKey       = "tools"
	sandboxModeKey = "sandbox_mode"
	auditVerifier  = "audit-verifier"
)

// agentAssetPaths are the files one agent prompt renders to, one per runner
// that resolves a roster off disk. agy's is a directory holding agent.md.
func agentAssetPaths(name string) []string {
	return []string{
		claudeAgentsDir + name + promptFileExt,
		codexAgentsDir + name + tomlExtension,
		agyAgentsDir + name + "/" + agyAgentFileName,
	}
}

// Agents left to Codex's default sandbox. Naming them keeps a new agent from
// inheriting the default by nobody's decision.
var defaultSandboxAgents = map[string]bool{}

// A lead omits tools so it can spawn; a specialist declares tools without Agent or Task so it cannot.
func TestAgentDepthAndSandboxAreDeclared(t *testing.T) {
	loaded, err := NewEmbeddedLoader().List(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	var agents int
	for _, prompt := range loaded {
		id := string(prompt.ID)
		if !strings.HasPrefix(id, agentIDPrefix) {
			continue
		}
		agents++
		name := path.Base(id)
		t.Run(name, func(t *testing.T) {
			tools, declared := frontmatterEntry(string(prompt.Content), toolsKey)
			lead := strings.HasPrefix(name, leadNamePrefix) && strings.HasSuffix(name, leadNameSuffix)
			switch {
			case lead && declared:
				t.Errorf("a lead declares tools %q, so it can no longer delegate", tools)
			case !lead && !declared:
				t.Error("a specialist declares no tools, so it inherits the spawn tool")
			}
			if tool := spawnTool(tools); tool != "" {
				t.Errorf("a specialist holds %s, so the tree can grow a fourth level", tool)
			}

			assets, err := Render(prompt)
			if err != nil {
				t.Fatal(err)
			}
			paths := make([]string, len(assets))
			for i, asset := range assets {
				paths[i] = asset.Path
			}
			if want := agentAssetPaths(name); !slices.Equal(paths, want) {
				t.Errorf("rendered %v, want %v", paths, want)
			}
			assertAgyAgent(t, assets, name, string(prompt.Content))

			codex := codexAsset(t, assets, name)
			switch want := wantSandbox(t, name); want {
			case "":
				if strings.Contains(codex, sandboxModeKey) {
					t.Errorf("agent in no sandbox set renders one:\n%s", codex)
				}
			default:
				if !strings.Contains(codex, want) {
					t.Errorf("Codex rendering wants %q:\n%s", want, codex)
				}
			}
		})
	}
	if agents == 0 {
		t.Fatal("no agent prompts are embedded")
	}
}

// Catches an agent that can run commands but is never told where scratch work goes.
func TestEveryAgentWithAShellCarriesTheScratchRule(t *testing.T) {
	loader := NewEmbeddedLoader()
	loaded, err := loader.List(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	rule, err := fs.ReadFile(embedded, scratchFolderFileName)
	if err != nil {
		t.Fatal(err)
	}
	var shells int
	for _, prompt := range loaded {
		if !strings.HasPrefix(string(prompt.ID), agentIDPrefix) {
			continue
		}
		tools, declared := frontmatterEntry(string(prompt.Content), toolsKey)
		if declared && !holdsTool(tools, "Bash") {
			continue
		}
		shells++
		if !strings.Contains(string(prompt.Content), string(rule)) {
			t.Errorf("%s can run commands but does not carry %s", prompt.ID, scratchFolderFileName)
		}
	}
	if shells == 0 {
		t.Fatal("no agent with a shell was found")
	}
}

func holdsTool(tools, name string) bool {
	return slices.ContainsFunc(strings.Split(tools, ","), func(tool string) bool {
		return strings.TrimSpace(tool) == name
	})
}

// spawnTool returns the first tool in a tools: list that can start a subagent.
func spawnTool(tools string) string {
	for _, tool := range strings.Split(tools, ",") {
		if tool = strings.TrimSpace(tool); tool == agentevent.ToolAgent || tool == agentevent.ToolTaskLegacy {
			return tool
		}
	}
	return ""
}

// wantSandbox is the sandbox line the maps the renderer consults call for. An
// agent in none of them is an undecided grant, not a default.
func wantSandbox(t *testing.T, name string) string {
	t.Helper()
	switch {
	case readOnlyAgents[name]:
		return fmt.Sprintf(codexSandboxFormat, strconv.Quote(sandboxReadOnly))
	case workspaceWriteAgents[name]:
		return fmt.Sprintf(codexSandboxFormat, strconv.Quote(sandboxWorkspaceWrite))
	case defaultSandboxAgents[name]:
		return ""
	default:
		t.Fatalf("%s belongs to no sandbox set: choose its Codex sandbox", name)
		return ""
	}
}

func assertAgyAgent(t *testing.T, assets []Rendered, name, source string) {
	t.Helper()
	agy := renderedAsset(t, assets, agyAgentsDir+name+"/"+agyAgentFileName)
	for _, key := range []string{"name", "description"} {
		rendered, declared := frontmatterEntry(agy, key)
		if !declared {
			t.Errorf("agy rendering declares no %s", key)
			continue
		}
		unquoted, err := strconv.Unquote(rendered)
		if err != nil {
			t.Errorf("agy %s is not a quoted scalar: %s", key, rendered)
			continue
		}
		if want, _ := frontmatterEntry(source, key); unquoted != want {
			t.Errorf("agy %s = %q, want %q", key, unquoted, want)
		}
	}
	if subagent, _ := frontmatterEntry(agy, agySubagentKey); subagent != "true" {
		t.Errorf("agy rendering is not declared a subagent: %s = %q", agySubagentKey, subagent)
	}

	_, body, split := strings.Cut(agy, frontmatterClose)
	if !split {
		t.Fatalf("agy rendering has no terminated frontmatter:\n%s", agy)
	}
	if strings.Contains(body, "\n# ") || strings.HasPrefix(strings.TrimLeft(body, "\n"), "# ") {
		t.Errorf("an H1 splits the prompt out of the section agy reads as the system prompt:\n%s", body)
	}
	if _, want, _ := strings.Cut(source, frontmatterClose); strings.TrimSpace(body) != strings.TrimSpace(want) {
		t.Errorf("agy body is not the source prompt:\n%s", body)
	}
}

func renderedAsset(t *testing.T, assets []Rendered, want string) string {
	t.Helper()
	for _, asset := range assets {
		if asset.Path == want {
			return string(asset.Content)
		}
	}
	t.Fatalf("no %s among %#v", want, assets)
	return ""
}

func codexAsset(t *testing.T, assets []Rendered, name string) string {
	t.Helper()
	return renderedAsset(t, assets, codexAgentsDir+name+tomlExtension)
}

func frontmatterEntry(text, key string) (string, bool) {
	if !strings.HasPrefix(text, frontmatterFence) {
		return "", false
	}
	end := strings.Index(text[len(frontmatterFence):], frontmatterClose)
	if end < 0 {
		return "", false
	}
	for _, line := range strings.Split(text[len(frontmatterFence):len(frontmatterFence)+end], "\n") {
		if name, value, ok := strings.Cut(line, ":"); ok && strings.TrimSpace(name) == key {
			return strings.TrimSpace(value), true
		}
	}
	return "", false
}

func TestEveryAgentPromptParsesToItsFileNameAndAPlainDescription(t *testing.T) {
	loaded, err := NewEmbeddedLoader().List(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	for _, prompt := range loaded {
		id := string(prompt.ID)
		if !strings.HasPrefix(id, agentIDPrefix) {
			continue
		}
		t.Run(path.Base(id), func(t *testing.T) {
			agent, err := parseAgentPrompt(prompt.Content)
			if err != nil {
				t.Fatal(err)
			}
			if agent.name != path.Base(id) {
				t.Errorf("name = %q, want %q", agent.name, path.Base(id))
			}
			if agent.description == "" || strings.ContainsAny(agent.description[:1], `"'>`) {
				t.Errorf("description = %q, want plain text", agent.description)
			}
		})
	}
}

func TestQuotedAndFoldedDescriptionsDecodeToPlainText(t *testing.T) {
	for name, source := range map[string]string{
		"quoted": "---\nname: probe\ndescription: \"Probes: things.\"\n---\n\nBody.\n",
		"folded": "---\nname: probe\ndescription: >\n  Probes:\n  things.\n---\n\nBody.\n",
	} {
		t.Run(name, func(t *testing.T) {
			agent, err := parseAgentPrompt([]byte(source))
			if err != nil {
				t.Fatal(err)
			}
			if agent.description != "Probes: things." {
				t.Fatalf("description = %q, want %q", agent.description, "Probes: things.")
			}
		})
	}
}

// Render is the only guard on a malformed agent source, and a source that
// cannot be parsed must stop a launch rather than stamp a half-built roster.
func TestRenderRejectsMalformedAgentPrompts(t *testing.T) {
	for name, probe := range map[string]struct {
		source string
		want   error
	}{
		"no frontmatter":    {"Body with no frontmatter.\n", ErrNoFrontmatter},
		"unterminated":      {"---\nname: probe\ndescription: Probes.\n", ErrUnterminatedFrontmatter},
		"no name":           {"---\ndescription: Probes.\n---\n\nBody.\n", ErrIncompleteAgentPrompt},
		"no description":    {"---\nname: probe\n---\n\nBody.\n", ErrIncompleteAgentPrompt},
		"empty description": {"---\nname: probe\ndescription:\n---\n\nBody.\n", ErrIncompleteAgentPrompt},
		"invalid yaml":      {"---\nname: probe\ndescription: [Probes.\n---\n\nBody.\n", ErrInvalidAgentFrontmatter},
	} {
		t.Run(name, func(t *testing.T) {
			_, err := Render(Prompt{ID: ID(agentIDPrefix + "probe"), Content: []byte(probe.source)})
			if !errors.Is(err, probe.want) {
				t.Fatalf("Render = %v, want %v", err, probe.want)
			}
		})
	}
}

// Only the orchestrator searches the thoughts root during Research.
func TestTheResearchLeadIsDeniedThoughtsSearch(t *testing.T) {
	loader := NewEmbeddedLoader()
	lead, err := loader.Load(context.Background(), ID(agentIDPrefix+"qrouton-research-lead"))
	if err != nil {
		t.Fatal(err)
	}
	if denied, _ := frontmatterEntry(string(lead.Content), "disallowedTools"); denied != "mcp__qrouton__search_thoughts" {
		t.Errorf("research lead disallowedTools = %q", denied)
	}
	assets, err := Render(lead)
	if err != nil {
		t.Fatal(err)
	}
	claude := renderedAsset(t, assets, claudeAgentsDir+"qrouton-research-lead"+promptFileExt)
	if denied, _ := frontmatterEntry(claude, "disallowedTools"); denied != "mcp__qrouton__search_thoughts" {
		t.Errorf("the Claude rendering drops disallowedTools:\n%s", claude)
	}
}

// The lead names are what the workbench reads a stage's lead off, so each must
// still name an agent prompt.
func TestLeadNamesNameAgentPrompts(t *testing.T) {
	for _, lead := range []string{ResearchLead, AuditLead, PlanningLead, ImplementationLead} {
		if _, err := fs.Stat(embedded, agentIDPrefix+lead+promptFileExt); err != nil {
			t.Errorf("lead %q names no agent prompt: %v", lead, err)
		}
	}
}

// The re-read must come from an agent that cannot edit the draft it checks.
func TestAuditLeadSpawnsReadOnlyVerifier(t *testing.T) {
	loader := NewEmbeddedLoader()
	lead, err := loader.Load(context.Background(), ID(agentIDPrefix+AuditLead))
	if err != nil {
		t.Fatal(err)
	}
	if !strings.Contains(string(lead.Content), "`"+auditVerifier+"`") {
		t.Errorf("audit lead does not spawn %s", auditVerifier)
	}
	verifier, err := loader.Load(context.Background(), ID(agentIDPrefix+auditVerifier))
	if err != nil {
		t.Fatal(err)
	}
	if tools, _ := frontmatterEntry(string(verifier.Content), toolsKey); tools != "Read, Grep, Glob, LS" {
		t.Errorf("%s tools = %q, want read-only", auditVerifier, tools)
	}
	if !readOnlyAgents[auditVerifier] {
		t.Errorf("%s is not in readOnlyAgents", auditVerifier)
	}
	assets, err := Render(verifier)
	if err != nil {
		t.Fatal(err)
	}
	want := fmt.Sprintf(codexSandboxFormat, strconv.Quote(sandboxReadOnly))
	if codex := codexAsset(t, assets, auditVerifier); !strings.Contains(codex, want) {
		t.Errorf("Codex rendering wants %q:\n%s", want, codex)
	}
}

// An audit's verdicts come from the code alone.
func TestTheAuditLeadIsDeniedTheThoughtsTools(t *testing.T) {
	const denied = "mcp__qrouton__search_thoughts, mcp__qrouton__read_thoughts"
	loader := NewEmbeddedLoader()
	lead, err := loader.Load(context.Background(), ID(agentIDPrefix+AuditLead))
	if err != nil {
		t.Fatal(err)
	}
	if got, _ := frontmatterEntry(string(lead.Content), "disallowedTools"); got != denied {
		t.Errorf("audit lead disallowedTools = %q", got)
	}
	assets, err := Render(lead)
	if err != nil {
		t.Fatal(err)
	}
	claude := renderedAsset(t, assets, claudeAgentsDir+AuditLead+promptFileExt)
	if got, _ := frontmatterEntry(claude, "disallowedTools"); got != denied {
		t.Errorf("the Claude rendering drops disallowedTools:\n%s", claude)
	}
}
