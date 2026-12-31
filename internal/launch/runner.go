package launch

import (
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"

	"github.com/kieranajp/qrouton/internal/agentevent"
	"github.com/kieranajp/qrouton/internal/atomicfile"
	"github.com/kieranajp/qrouton/internal/codex"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/environ"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/workbench"
)

type Runner struct {
	ID       string
	Label    string
	Command  []string
	Path     string
	Override bool
	// Profile is the account the runner launches on; the zero value is the default.
	Profile config.RunnerProfile
}

type runnerSpec struct {
	ID      string
	Label   string
	Command []string
	// Resume turns a fresh argv into one continuing the last conversation.
	Resume func(argv []string) []string
	// ResumeID continues the conversation it names. A runner without one cannot
	// name a conversation, so it always resumes the last.
	ResumeID func(argv []string, conversation string) []string
	// Prompt appends the opening message the way this runner accepts it.
	Prompt func(argv []string, message string) []string
	// MCP points the runner at a qrouton MCP server, which is the part of the
	// wiring an eval stands its own binary into.
	MCP func(bin string, args []string) (MCPWiring, error)
	// Inject adds MCP and hook configuration, and answers the environment the
	// runner is launched with.
	Inject func(argv []string, c injectContext) (outArgv, env []string, err error)
	// Hooks are the agent-event hooks Inject wires, which is everything the
	// workbench can learn about the runner's agents.
	Hooks []string
	// ProfileEnv names the variable that moves the runner's state to a profile
	// folder, and is empty for a runner without profiles.
	ProfileEnv string
	// CredentialEnv are the variables that outrank a stored login.
	CredentialEnv []string
	LoginArgs     []string
	StatusArgs    []string
	ReadStatus    func(out []byte, exit int) SignIn
	Conversation  *conversationSpec
}

type injectContext struct {
	qroutonBin string
	dir        string
	handle     workbench.Handle
	mcpArgs    []string
	generation uint64
	profileDir string
	// override is true when the user replaced this runner's command, which
	// OpenCode reads before it writes a permission default over their config.
	override bool
}

var claudeHooks = []string{
	agentevent.HookSubagentStart, agentevent.HookSubagentStop,
	agentevent.HookNotification, agentevent.HookStop, agentevent.HookStopFailure,
	agentevent.HookPreToolUse, agentevent.HookPostToolUse, agentevent.HookPostToolUseFailure,
	agentevent.HookUserPromptSubmit, agentevent.HookSessionStart,
}

var agyHooks = []string{
	agentevent.HookPreInvocation, agentevent.HookPreToolUse, agentevent.HookPostToolUse, agentevent.HookStop,
}

var runnerSpecs = []runnerSpec{
	{
		ID: runnerIDClaude, Label: runnerLabelClaude,
		Command:    []string{runnerIDClaude, claudeSkipPermissionsFlag},
		Resume:     resumeWith(claudeContinueFlag),
		ResumeID:   resumeClaude,
		Prompt:     promptAsArgument,
		MCP:        claudeMCP,
		Inject:     injectClaude,
		Hooks:      claudeHooks,
		ProfileEnv: claudeConfigDirEnvVar,
		CredentialEnv: []string{claudeUseBedrockEnvVar, claudeUseVertexEnvVar, claudeUseFoundryEnvVar,
			anthropicAuthTokenEnvVar, anthropicAPIKeyEnvVar, claudeOAuthTokenEnvVar},
		LoginArgs:    []string{claudeAuthCmd, claudeLoginCmd},
		StatusArgs:   []string{claudeAuthCmd, claudeStatusCmd, claudeJSONFlag},
		ReadStatus:   readClaudeStatus,
		Conversation: claudeConversation,
	},
	{
		ID: runnerIDCodex, Label: runnerLabelCodex,
		Command:       []string{runnerIDCodex, codexBypassSandboxFlag},
		Resume:        resumeWith(codexResumeCmd, codexResumeLast),
		Prompt:        promptAsArgument,
		MCP:           codexMCP,
		Inject:        injectCodex,
		Hooks:         []string{agentevent.HookSubagentStart, agentevent.HookSubagentStop},
		ProfileEnv:    codex.HomeEnvVar,
		CredentialEnv: []string{codexAPIKeyEnvVar, codexAccessTokenEnvVar},
		LoginArgs:     []string{codexLoginCmd},
		StatusArgs:    []string{codexLoginCmd, codexStatusCmd},
		ReadStatus:    readCodexStatus,
	},
	{
		ID: runnerIDOpenCode, Label: runnerLabelOpenCode,
		Command: []string{runnerIDOpenCode, openCodeAutoFlag},
		Resume:  resumeWith(claudeContinueFlag),
		Prompt:  promptBehindFlag(openCodePromptFlag),
		MCP:     openCodeMCP,
		Inject:  injectOpenCode,
	},
	{
		ID: runnerIDAgy, Label: runnerLabelAgy,
		Command: []string{runnerIDAgy, agySkipPermissionsFlag},
		Resume:  resumeWith(agyContinueFlag),
		Prompt:  promptBehindFlag(agyPromptInteractiveFlag),
		MCP:     agyMCP,
		Inject:  injectAgy,
		Hooks:   agyHooks,
	},
}

var builtinRunners = builtins()

func builtins() []Runner {
	out := make([]Runner, len(runnerSpecs))
	for i, spec := range runnerSpecs {
		out[i] = Runner{ID: spec.ID, Label: spec.Label, Command: slices.Clone(spec.Command)}
	}
	return out
}

// RunnerHooks are the agent-event hooks a runner is launched with; an unknown
// runner has none.
func RunnerHooks(id string) []string {
	spec, _ := specFor(id)
	return slices.Clone(spec.Hooks)
}

// RunnerLabel is what a runner is called on screen, and empty for one qrouton
// does not launch.
func RunnerLabel(id string) string {
	spec, _ := specFor(id)
	return spec.Label
}

// DefaultCommand is what starts a runner that has no configured override.
func DefaultCommand(id string) []string {
	spec, _ := specFor(id)
	return slices.Clone(spec.Command)
}

func specFor(id string) (runnerSpec, bool) {
	for _, spec := range runnerSpecs {
		if spec.ID == id {
			return spec, true
		}
	}
	return runnerSpec{}, false
}

func resumeWith(flags ...string) func([]string) []string {
	return func(argv []string) []string { return append(argv, flags...) }
}

// resumeClaude names the conversation. A missing one then fails the launch,
// where --continue would silently start afresh.
func resumeClaude(argv []string, conversation string) []string {
	return append(argv, claudeResumeFlag, conversation)
}

// namedConversation is the recorded conversation a resume names, for a runner
// that can name one.
func namedConversation(r Runner, dir string) (session.Conversation, bool) {
	if spec, ok := specFor(r.ID); !ok || spec.ResumeID == nil {
		return session.Conversation{}, false
	}
	return session.ReadConversation(dir)
}

func promptAsArgument(argv []string, message string) []string {
	return append(argv, message)
}

func promptBehindFlag(flag string) func([]string, string) []string {
	return func(argv []string, message string) []string { return append(argv, flag, message) }
}

var findExecutable = environ.LookPath

// Runners applies configured overrides to qrouton's supported runners and
// reports which are installed. An override naming something qrouton cannot wire
// up is an error rather than a no-op: MCP and hook injection is per-runner, so
// an unrecognised command would launch without any of it.
func Runners(cfg *config.Config) ([]Runner, error) {
	out := make([]Runner, len(builtinRunners))
	copy(out, builtinRunners)
	byID := make(map[string]int, len(out))
	for i := range out {
		byID[out[i].ID] = i
	}
	for id, command := range cfg.Launch {
		i, ok := byID[id]
		if !ok {
			return nil, fmt.Errorf("%w: %q (supported: %s)", ErrUnsupportedOverride, id, strings.Join(builtinIDs(), ", "))
		}
		// An empty override would otherwise leave Command[0] to be looked up as
		// "", reporting the runner as simply not installed.
		if len(command) == 0 {
			return nil, fmt.Errorf("%w: %q", ErrEmptyOverride, id)
		}
		out[i].Command = append([]string(nil), command...)
		out[i].Override = true
	}
	for id := range cfg.Profiles {
		if spec, _ := specFor(id); spec.ProfileEnv == "" {
			return nil, fmt.Errorf("%w: %q", ErrProfilesUnsupported, id)
		}
	}
	for i := range out {
		out[i].Path, _ = findExecutable(out[i].Command[0])
	}
	return out, nil
}

func builtinIDs() []string {
	ids := make([]string, len(builtinRunners))
	for i, runner := range builtinRunners {
		ids[i] = runner.ID
	}
	return ids
}

// ByID returns the installed runner matching id, which may be a runner
// identifier ("claude") or the command qrouton would run ("claude", or a path
// to it). An uninstalled or unknown runner is an error: the caller asked for
// something specific, so silently substituting another would be wrong.
func ByID(cfg *config.Config, id string) (Runner, error) {
	runners, err := Runners(cfg)
	if err != nil {
		return Runner{}, err
	}
	for _, runner := range runners {
		if runner.Path == "" {
			continue
		}
		if runner.ID == id || runner.Command[0] == id || filepath.Base(runner.Command[0]) == id {
			return runner, nil
		}
	}
	return Runner{}, fmt.Errorf("%w: %q", ErrRunnerUnavailable, id)
}

func FirstInstalled(cfg *config.Config) (Runner, error) {
	runners, err := Runners(cfg)
	if err != nil {
		return Runner{}, err
	}
	for _, runner := range runners {
		if runner.Path != "" {
			return runner, nil
		}
	}
	return Runner{}, ErrNoRunnerInstalled
}

// WithProfile puts r on its profile id, and leaves it on the default for an
// empty id. A profile missing from cfg is an error, never the default: that
// would resume the work under another account.
func WithProfile(cfg *config.Config, r Runner, id string) (Runner, error) {
	if id == "" {
		return r, nil
	}
	profile, ok := cfg.Profile(r.ID, id)
	if !ok {
		return Runner{}, fmt.Errorf(profileUnavailableFormat, ErrProfileUnavailable, r.ID, id)
	}
	r.Profile = profile
	return r, nil
}

func runnerLaunch(r Runner, qroutonBin, dir string, editor EditorCommand, handle workbench.Handle, generation uint64, resume bool, prompt string) ([]string, []string, error) {
	// Runner's fields are exported, so a hand-built one can still reach here
	// without the per-runner wiring the launch path needs.
	spec, ok := specFor(r.ID)
	if !ok {
		return nil, nil, fmt.Errorf("%w: %q", ErrUnsupportedRunner, r.ID)
	}
	if r.Profile.ID != "" && spec.ProfileEnv == "" {
		return nil, nil, fmt.Errorf("%w: %q", ErrProfilesUnsupported, r.ID)
	}
	var conversation string
	if resume {
		named, _ := namedConversation(r, dir)
		conversation = named.ID
	}
	argv, env, err := spec.Inject(runnerArgv(spec, r, resume, conversation, sessionMode(dir), sessionTicket(dir), prompt), injectContext{
		qroutonBin: qroutonBin,
		dir:        dir,
		handle:     handle,
		generation: generation,
		profileDir: r.Profile.Dir,
		mcpArgs: []string{InternalCommand, MCPSubcommand, sessionRootFlag, dir,
			editorJSONFlag, editor.Marshal(), workbenchJSONFlag, handle.Marshal()},
		override: r.Override,
	})
	if err != nil || r.Profile.ID == "" {
		return argv, env, err
	}
	if err := PrepareProfileDir(r.Profile.Dir); err != nil {
		return nil, nil, err
	}
	return argv, workbench.WithEnv(env, spec.ProfileEnv, r.Profile.Dir), nil
}

func injectClaude(argv []string, c injectContext) ([]string, []string, error) {
	mcp, err := claudeMCP(c.qroutonBin, c.mcpArgs)
	if err != nil {
		return nil, nil, err
	}
	if name := sessionName(c.dir); name != "" {
		argv = append(argv, claudeNameFlag, name)
	}
	argv = append(argv, mcp.Args...)
	// Event hooks are async, so a tool call never waits on the workbench; the
	// tracker accepts events in any order. The notice hook is synchronous so its
	// context lands in the turn it fired in.
	event := hookEntry{command: agentEventCommand(c, runnerIDClaude), async: true}
	notice := hookEntry{command: noticeHookCommand(c.qroutonBin, c.dir)}
	hooks := map[string]any{}
	for _, hook := range claudeHooks {
		entries := []hookEntry{event}
		if slices.Contains(noticeHooks, hook) {
			entries = append(entries, notice)
		}
		hooks[hook] = commandHook(entries...)
	}
	// Strings and maps of them: marshalling cannot fail.
	settings, _ := json.Marshal(map[string]any{claudeHooksKey: hooks})
	env := workbench.WithEnv(os.Environ(), claudeMaintainProjectWorkingDirEnvVar,
		claudeMaintainProjectWorkingDirValue)
	return append(argv, claudeSettingsFlag, string(settings)), env, nil
}

func agentEventCommand(c injectContext, provider string) string {
	return ShellQuote(c.qroutonBin) + " " + InternalCommand + " " + AgentEventSubcommand +
		" " + workbenchJSONFlag + " " + ShellQuote(c.handle.Marshal()) +
		" " + generationFlag + " " + fmt.Sprint(c.generation) +
		" " + providerFlag + " " + provider
}

func injectCodex(argv []string, c injectContext) ([]string, []string, error) {
	mcp, err := codexMCP(c.qroutonBin, c.mcpArgs)
	if err != nil {
		return nil, nil, err
	}
	argv = append(argv, mcp.Args...)
	// Codex defaults to one level of nesting, which is a lead that cannot spawn
	// the specialists qrouton's topology has it delegate to. Raise it, unless
	// the user's own command already asks for at least as much.
	if codex.MaxDepth(c.profileDir, argv) < codex.RequiredMaxDepth {
		argv = append(argv, codex.ConfigFlag, codex.MaxDepthSetting(codex.RequiredMaxDepth))
	}
	hookCommand := fmt.Sprintf(codexAgentEventCommandFormat, agentevent.QroutonBinEnvVar)
	hook := fmt.Sprintf(codexCommandHookFormat, quotedConfigString(hookCommand), codexHookTimeoutSeconds)
	if !c.override {
		argv = append(argv, codexBypassHookTrustFlag)
	}
	notice := fmt.Sprintf(codexCommandHookFormat, quotedConfigString(noticeHookCommand(c.qroutonBin, c.dir)), codexHookTimeoutSeconds)
	argv = append(argv,
		codex.ConfigFlag, codexSubagentStartHook+hook,
		codex.ConfigFlag, codexSubagentStopHook+hook,
		codex.ConfigFlag, codexPostToolUseHook+notice,
		codex.ConfigFlag, codexUserPromptSubmitHook+notice,
	)
	return argv, agentEventEnv(c, runnerIDCodex), nil
}

func quotedConfigString(value string) string {
	quoted, _ := json.Marshal(value) // marshalling a string cannot fail
	return string(quoted)
}

func agentEventEnv(c injectContext, provider string) []string {
	env := os.Environ()
	env = workbench.WithEnv(env, agentevent.QroutonBinEnvVar, c.qroutonBin)
	env = workbench.WithEnv(env, agentevent.WorkbenchEnvVar, c.handle.Marshal())
	env = workbench.WithEnv(env, agentevent.GenerationEnvVar, fmt.Sprint(c.generation))
	env = workbench.WithEnv(env, agentevent.ProviderEnvVar, provider)
	return env
}

// injectOpenCode is the one runner configured through the environment rather
// than argv, and the one qrouton has to merge into a config the user may
// already be passing.
func injectOpenCode(argv []string, c injectContext) ([]string, []string, error) {
	var extra map[string]any
	if !c.override {
		extra = map[string]any{openCodePermissionKey: openCodeAllowValue}
	}
	config, err := openCodeConfig(c.qroutonBin, c.mcpArgs, extra)
	if err != nil {
		return nil, nil, err
	}
	return argv, workbench.WithEnv(os.Environ(), openCodeConfigEnvVar, config), nil
}

// injectAgy moves agy's whole configuration root into the session, because a
// session-scoped MCP server can be declared nowhere else. Only the server and
// hook documents are generated; the rest of the root links back to the user's own, so
// their model, their history and their trusted workspaces still apply.
func injectAgy(argv []string, c injectContext) ([]string, []string, error) {
	home := sessionpaths.AgyHome(c.dir)
	config := filepath.Join(home, agyMCPConfigPath())
	if err := sessionpaths.CheckReal(c.dir, filepath.Dir(config)); err != nil {
		return nil, nil, err
	}
	if err := os.MkdirAll(filepath.Dir(config), dirMode); err != nil {
		return nil, nil, err
	}
	if err := linkGeminiRoot(home); err != nil {
		return nil, nil, err
	}
	content, err := agyMCPConfig(config, c.qroutonBin, c.mcpArgs)
	if err != nil {
		return nil, nil, err
	}
	if err := os.WriteFile(config, []byte(content), configMode); err != nil {
		return nil, nil, err
	}
	if err := writeAgyHooks(filepath.Join(filepath.Dir(config), agyHooksName), c); err != nil {
		return nil, nil, err
	}
	return append(argv, agyGeminiDirFlag, home), os.Environ(), nil
}

// writeAgyHooks adds qrouton's hooks to a fresh copy of the user's, or links theirs if it cannot be parsed.
// path may already link to the user's file, so it is replaced and never written through.
func writeAgyHooks(path string, c injectContext) error {
	userHome, err := os.UserHomeDir()
	if err != nil {
		return err
	}
	users := filepath.Join(userHome, geminiDirName, agyConfigDirName, agyHooksName)
	hooks := map[string]any{}
	raw, err := os.ReadFile(users)
	if err == nil && len(bytes.TrimSpace(raw)) > 0 {
		err = json.Unmarshal(raw, &hooks)
	}
	if err != nil && !errors.Is(err, fs.ErrNotExist) {
		if err := os.Remove(path); err != nil && !errors.Is(err, fs.ErrNotExist) {
			return err
		}
		return os.Symlink(users, path)
	}
	if hooks == nil {
		hooks = map[string]any{}
	}
	entry := agyHookEntry
	for n := 2; hooks[entry] != nil; n++ {
		entry = fmt.Sprintf(agyHookEntryFormat, agyHookEntry, n)
	}
	hooks[entry] = agyHookDefinition(c)
	content, err := json.Marshal(hooks)
	if err != nil {
		return err
	}
	return atomicfile.Replace(path, content, configMode)
}

func agyHookDefinition(c injectContext) map[string]any {
	command := agentEventCommand(c, runnerIDAgy)
	definition := map[string]any{}
	for _, hook := range agyHooks {
		answer := agyHookNothing
		if hook == agentevent.HookPreToolUse || hook == agentevent.HookStop {
			answer = agyHookAllow
		}
		handlers := []map[string]any{{claudeTypeKey: claudeCommandType,
			claudeCommandKey: fmt.Sprintf(agyHookFormat, command, answer), agyTimeoutKey: agyHookTimeout}}
		definition[hook] = handlers
		if hook == agentevent.HookPreToolUse || hook == agentevent.HookPostToolUse {
			definition[hook] = []map[string]any{{agyMatcherKey: agyMatchAll, claudeHooksKey: handlers}}
		}
	}
	return definition
}

// linkGeminiRoot links the user's .gemini tree into the session's, entry by
// entry, so the files qrouton generates are all that differs.
func linkGeminiRoot(home string) error {
	userHome, err := os.UserHomeDir()
	if err != nil {
		return err
	}
	root := filepath.Join(userHome, geminiDirName)
	// The config directory is shadowed rather than linked: qrouton owns
	// files inside it, and a link would put them in the user's tree.
	if err := linkEntries(root, home, agyConfigDirName); err != nil {
		return err
	}
	return linkEntries(filepath.Join(root, agyConfigDirName),
		filepath.Join(home, agyConfigDirName), agyMCPConfigName, agyHooksName)
}

// linkEntries symlinks every entry of source into destination, skipping the
// names qrouton generates. A missing source is a machine agy has not run on.
// Whatever is already in destination for real is left alone: replacing it with
// a link would discard what agy put there.
func linkEntries(source, destination string, generated ...string) error {
	entries, err := os.ReadDir(source)
	if err != nil {
		if errors.Is(err, fs.ErrNotExist) {
			return nil
		}
		return err
	}
	for _, entry := range entries {
		if slices.Contains(generated, entry.Name()) {
			continue
		}
		link, target := filepath.Join(destination, entry.Name()), filepath.Join(source, entry.Name())
		if info, err := os.Lstat(link); err == nil {
			if info.Mode()&os.ModeSymlink == 0 {
				continue
			}
			if current, err := os.Readlink(link); err == nil && current == target {
				continue
			}
			if err := os.Remove(link); err != nil {
				return err
			}
		}
		if err := os.Symlink(target, link); err != nil {
			return err
		}
	}
	return nil
}

// MCPWiring is how one runner is told about a qrouton MCP server: arguments for
// its command line, environment entries for the runner configured that way, and
// a document for the runner that reads one off disk.
type MCPWiring struct {
	Args []string
	Env  []string
	File MCPFile
}

// MCPFile is a configuration document a runner reads from its own configuration
// root. Path is relative to that root, which the launch path moves per session.
type MCPFile struct {
	Path    string
	Content string
}

// RunnerMCPWiring points runner id at bin, invoked with args, as its qrouton MCP
// server. An eval stands its own binary and mock arguments in here, so a graded
// run reaches the tool surface the way a launched one does.
func RunnerMCPWiring(id, bin string, args []string) (MCPWiring, error) {
	spec, ok := specFor(id)
	if !ok {
		return MCPWiring{}, fmt.Errorf("%w: %q", ErrUnsupportedRunner, id)
	}
	return spec.MCP(bin, args)
}

func claudeMCP(bin string, args []string) (MCPWiring, error) {
	config, _ := json.Marshal(map[string]any{claudeMCPServersKey: map[string]any{serverName: map[string]any{
		claudeTypeKey: claudeStdioType, claudeCommandKey: bin, claudeArgsKey: args}}})
	return MCPWiring{Args: []string{claudeMCPConfigFlag, string(config)}}, nil
}

func codexMCP(bin string, args []string) (MCPWiring, error) {
	command, _ := json.Marshal(bin)
	encoded, _ := json.Marshal(args)
	return MCPWiring{Args: []string{
		codex.ConfigFlag, codexMCPCommandKey + string(command),
		codex.ConfigFlag, codexMCPArgsKey + string(encoded)}}, nil
}

func openCodeMCP(bin string, args []string) (MCPWiring, error) {
	config, err := openCodeConfig(bin, args, nil)
	if err != nil {
		return MCPWiring{}, err
	}
	return MCPWiring{Env: workbench.WithEnv(nil, openCodeConfigEnvVar, config)}, nil
}

// openCodeConfig merges the qrouton MCP server, and whatever else the launch
// asks for, into the config OpenCode is already being passed.
func openCodeConfig(bin string, args []string, extra map[string]any) (string, error) {
	content := map[string]any{}
	if existing := os.Getenv(openCodeConfigEnvVar); existing != "" {
		if err := json.Unmarshal([]byte(existing), &content); err != nil {
			return "", fmt.Errorf("%s: %w", openCodeConfigEnvVar, err)
		}
	}
	servers, _ := content[openCodeMCPKey].(map[string]any)
	if servers == nil {
		servers = map[string]any{}
	}
	servers[serverName] = map[string]any{
		claudeTypeKey: openCodeLocalType, claudeCommandKey: append([]string{bin}, args...), openCodeEnabledKey: true}
	content[openCodeMCPKey] = servers
	for key, value := range extra {
		content[key] = value
	}
	b, err := json.Marshal(content)
	if err != nil {
		return "", err
	}
	return string(b), nil
}

// agyMCPConfigPath is the only place agy looks for MCP servers, relative to the
// configuration root --gemini_dir moves.
func agyMCPConfigPath() string { return filepath.Join(agyConfigDirName, agyMCPConfigName) }

func agyMCP(bin string, args []string) (MCPWiring, error) {
	content, err := agyMCPConfig("", bin, args)
	if err != nil {
		return MCPWiring{}, err
	}
	return MCPWiring{File: MCPFile{Path: agyMCPConfigPath(), Content: content}}, nil
}

// agyMCPConfig merges the qrouton server into the document at existing, so
// servers a previous launch wrote or the user added by hand survive. agy reads
// the file as HuJSON, so a hand-edited one can carry comments encoding/json
// refuses; failing beats writing a document their servers are missing from.
func agyMCPConfig(existing, bin string, args []string) (string, error) {
	content := map[string]any{}
	if existing != "" {
		raw, err := os.ReadFile(existing)
		if err != nil && !errors.Is(err, fs.ErrNotExist) {
			return "", err
		}
		if trimmed := strings.TrimSpace(string(raw)); trimmed != "" {
			if err := json.Unmarshal([]byte(trimmed), &content); err != nil {
				return "", fmt.Errorf("%s: %w", existing, err)
			}
		}
	}
	servers, _ := content[claudeMCPServersKey].(map[string]any)
	if servers == nil {
		servers = map[string]any{}
	}
	servers[serverName] = map[string]any{
		claudeTypeKey: claudeStdioType, claudeCommandKey: bin, claudeArgsKey: args}
	content[claudeMCPServersKey] = servers
	b, err := json.Marshal(content)
	if err != nil {
		return "", err
	}
	return string(b), nil
}

type hookEntry struct {
	command string
	async   bool
}

// noticeHooks are the events a running agent takes queued notices on: a busy
// one at its next tool call, an idle one at the user's next prompt.
var noticeHooks = []string{agentevent.HookPostToolUse, agentevent.HookUserPromptSubmit}

func noticeHookCommand(qroutonBin, dir string) string {
	return fmt.Sprintf(noticeHookFormat, ShellQuote(sessionpaths.AgentNotice(dir)), ShellQuote(qroutonBin), ShellQuote(dir))
}

func commandHook(hooks ...hookEntry) []map[string]any {
	entries := make([]map[string]any, len(hooks))
	for i, hook := range hooks {
		entries[i] = map[string]any{claudeTypeKey: claudeCommandType, claudeCommandKey: hook.command}
		if hook.async {
			entries[i][claudeAsyncKey] = true
		}
	}
	return []map[string]any{{claudeHooksKey: entries}}
}

// ShellQuote single-quotes s so it survives as one word in the POSIX shell that
// runs hook commands and window commands. Go's %q double-quoting would leave $,
// backticks, and backslashes live for the shell.
func ShellQuote(s string) string {
	return shellQuoteChar + strings.ReplaceAll(s, shellQuoteChar, shellQuoteEscape) + shellQuoteChar
}

func runnerArgv(spec runnerSpec, r Runner, resume bool, conversation, mode, provider, prompt string) []string {
	argv := slices.Clone(r.Command)
	if resume {
		if conversation != "" && spec.ResumeID != nil {
			argv = spec.ResumeID(argv, conversation)
		} else {
			argv = spec.Resume(argv)
		}
		if resumed := strings.TrimSpace(prompt); resumed != "" {
			argv = spec.Prompt(argv, resumed)
		}
		return argv
	}
	return spec.Prompt(argv, openingMessage(mode, provider, prompt))
}

// An external request is attributed to the provider it came from, and to
// nothing when no provider claims it.
func openingMessage(mode, provider, initialPrompt string) string {
	message := openingMessageRPI
	if mode == string(session.ModeAssistant) {
		message = openingMessageAssistant
	}
	prompt := strings.TrimSpace(initialPrompt)
	if prompt == "" {
		return message
	}
	if provider == "" {
		return message + requestSeparator + prompt
	}
	return message + fmt.Sprintf(providerRequestSeparator, provider) + prompt
}
