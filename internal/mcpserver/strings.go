package mcpserver

import (
	"time"

	"github.com/kieranajp/qrouton/internal/sessionpaths"
)

const (
	bugReportIDBytes         = 16
	bugReportPollFailures    = 3
	bugReportPollInterval    = 250 * time.Millisecond
	bugReportFinishAllowance = 35 * time.Second
	bugReportNotification    = "A qrouton bug report is ready. Open this session and choose Review bug report in the Agent header. Only Create issue sends it to GitHub."
)

const (
	// editorWindowName is the reserved registry key for the single editor
	// window; others are keyed by the caller-supplied name.
	editorWindowName = "editor"

	defaultCommandWindowName = "command"
	defaultAssetsWindowName  = "assets"

	// diffWindowName labels an all-repos diff; a single repo appends its basename.
	diffWindowName      = "diff"
	diffWindowSeparator = ":"

	notifyWindowName = "notify"

	// readWindowLimit caps how much output read_window returns to the agent. The
	// tail is kept, because that is where fresh output lands.
	readWindowLimit = 20000

	shellBin       = "sh"
	shellLoginFlag = "-lc"

	currentDir = "."
)

const notifyWindowLabel = "qrouton"

const (
	openedFileFormat = "Opened %s at line %d in an editor tab " +
		"(it stays open until the user quits the editor; the conversation keeps focus)."

	renderedFileFormat = "Showing %s rendered in a pane the user can read and scroll " +
		"(it stays open until they close it; the conversation keeps focus). %s"

	renderedSpanVisibleFormat = "Showing %s rendered in a pane, scrolled to %s with the requested source " +
		"range visible in a measured block (the conversation keeps focus). %s"

	renderedSpanUnverifiedFormat = "Showing %s rendered in a pane and requested %s, but its position could " +
		"not be verified (the conversation keeps focus). %s"

	auditProblemsFormat = "\n\nqrouton found problems in this audit. Fix them, then open the file again:\n- %s"
	auditProblemJoiner  = "\n- "

	singleLineFormat = "line %d"
	lineRangeFormat  = "lines %d-%d"

	runningFormat = "Started a process in tab %q (cwd %s). The user can close the tab, " +
		"or call " + toolReadWindow + " with name %q to see its " +
		"output and " + toolCloseWindow + " %q to close it."

	noOutputFormat  = "Window %q: no output captured."
	truncatedPrefix = "…(earlier output truncated)…\n"

	terminalRunningFormat          = "Terminal: %s; exit_code: null."
	terminalExitedFormat           = "Terminal: %s; exit_code: %d."
	viewportMeasurementUnavailable = "Viewport: measurement unavailable."

	viewportUnavailableUnselected = "Viewport: unavailable because the document tab is not selected."
	viewportUnavailableSelected   = "Viewport: selected, but the window has not measured it."
	viewportMeasuredEmpty         = "Viewport: selected and measured; no source-mapped blocks are visible."
	viewportMeasuredFormat        = "Viewport: selected and measured; visible source blocks: %s."
	viewportRangeJoiner           = ", "

	closedFormat = "Closed window %q."

	showingDiffFormat = "Showing the diff for %s in window %q. %s"
	emptyDiffFormat   = "No changes in %s."
	allReposScope     = "all session repos"
	sessionRootScope  = "the session root"

	artefactCreatedFormat = "Created %s. Fill it in place."
	summarySetFormat      = "Session summary set (%d of %d characters)."

	notifiedFormat     = "Notified the user: %s"
	openedAssetsFormat = "Showing %d assets in gallery %q. Current asset: 1 of %d."
	looseAssetsFormat  = "\n\nThese files sit directly in " + sessionpaths.AssetsFolder + "/: %s. Move them into a descriptively named subfolder, so the user can reopen them from Documents as a gallery of their own."
	looseAssetJoiner   = ", "

	noWindowsOpen     = "No qrouton-managed windows are open."
	openWindowsPrefix = "Open windows: "
	openWindowsSuffix = "."
	windowNameJoiner  = ", "

	// escalationConfirmedMessage is the confirm-path return. In practice the
	// agent supervisor replaces this process before the poll observes a
	// confirmed outcome, so this string exists for completeness and for tests.
	escalationConfirmedMessage = "Escalated: the session is now in RPI mode."

	escalationCancelledMessage = "The picker was cancelled. Still Assistant — carry on."

	escalationTimeoutMessage = "The picker is still open; the user hasn't confirmed or cancelled yet."
)

const (
	gitBin          = "git"
	gitDirFlag      = "-C"
	gitNoPager      = "--no-pager"
	gitDiffCmd      = "diff"
	gitStagedFlag   = "--staged"
	gitEndOfOptions = "--"
	gitMergeBaseCmd = "merge-base"
	gitRevParseCmd  = "rev-parse"
	gitGitDirFlag   = "--git-dir"
	gitHead         = "HEAD"
	gitOptionPrefix = "-"
	shortRevision   = 7
	hiddenPrefix    = "."

	diffRepoHeaderFormat = "\n=== %s/ ===\n"

	comparedFormat        = "Compared %s."
	comparedJoiner        = "; "
	mergeBaseNoteFormat   = "%s vs merge base with %s (%s)"
	headFallbackFormat    = "%s vs HEAD, because %s"
	noManifestEntryReason = "the manifest does not list it"
	noBaseBranchReason    = "the manifest names no base branch for it"
	noMergeBaseFormat     = "it has no merge base with %s"
	unstagedComparison    = "the working tree with the index"
	stagedComparison      = "the index with HEAD"
	stagedBaseFormat      = "the index with %s"
	baseComparisonFormat  = "the working tree with %s"
)

const (
	keyMessage = "message"
)

const (
	focusedAssetFormat    = "Selected asset %d of %d in gallery %q (the conversation keeps keyboard focus)."
	focusAssetErrorFormat = "focus asset in %q: %w"
)

const (
	vaultWindowName = "thoughts"

	vaultReadyHeader    = "Lexical and semantic channels ready. "
	vaultBM25OnlyFormat = "Lexical %s; semantic unavailable (%s), so these hits are BM25 only. "
	vaultPartialFormat  = "Lexical ready; semantic partial, with %d windows still embedding, so dense ranks only what is embedded. "
	vaultEvidenceNote   = "Scores are raw rank evidence, not relevance: read a hit before relying on it.\n"
	vaultNoHits         = "No hits. Carry on with fresh investigation."
	vaultUnknownKind    = "unknown kind"
	vaultHitFormat      = "\n%d. %s [%s] %s\n   ref %s, %s, %s\n"
	vaultBM25Format     = "bm25 #%d (%.4f)"
	vaultDenseFormat    = "dense #%d (cosine %.4f)"
	vaultEvidenceJoiner = ", "
	vaultEvidenceFormat = "   %s; fused #%d, admitted by %s\n   %s\n"

	vaultReadFormat       = "%s (%s, ref %s), lines %d-%d of %d:\n\n"
	vaultTruncatedFormat  = "\n…(cut at %d characters; read a line range for the rest)…"
	vaultOpenedFormat     = "Showing %s (%s) rendered in a pane (the conversation keeps focus)."
	vaultOpenedSpanFormat = "Showing %s (%s) rendered in a pane, marking %s (the conversation keeps focus)."
)
