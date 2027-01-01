package session

// Git plumbing and path fragments the session lifecycle depends on, plus the
// scaffold a fresh session starts with.

import (
	"regexp"
	"time"

	"github.com/kieranajp/qrouton/internal/kinds"
)

const (
	// slugSeparator joins and pads slug components; branchSeparator divides a
	// branch prefix from its slug.
	slugSeparator   = "-"
	branchSeparator = "/"
	repoIDSeparator = "/"

	dirMode         = 0o755
	fileMode        = 0o644
	privateFileMode = 0o600
	ownerAccess     = 0o700

	agentNoticeSeparator = "\n\n"

	transcriptExt = ".jsonl"

	gitBin = "git"

	// dirFlag runs a git command against a directory without cd-ing to it.
	dirFlag = "-C"

	// remoteName is the only remote a mirror has: qrouton clones from the
	// canonical origin and never adds another.
	remoteName = "origin"

	// remoteRefPrefix addresses a branch as the mirror sees it.
	remoteRefPrefix = remoteName + "/"

	// mirrorsDirName holds the shared bare mirrors, one per repository, beneath
	// the workspace root rather than inside any session.
	mirrorsDirName = ".mirrors"

	// gitDirSuffix is the extension a bare clone carries.
	gitDirSuffix = ".git"

	// sshURLFormat is the clone URL qrouton assumes for a GitHub repository when
	// the API did not supply one.
	sshURLFormat = "git@github.com:%s/%s" + gitDirSuffix

	// commitRefSuffix resolves a ref to the commit it points at, so a tag or an
	// annotated object still pins a revision.
	commitRefSuffix = "^{commit}"
)

// outlivedCheckoutMessages appear in git's output when a checkout has outlived
// its worktree metadata. Git 2.56 reports a dangling gitfile with the second.
var outlivedCheckoutMessages = []string{
	"not a git repository",
	"gitfile does not point to a valid repository",
}

// gitSkipped begin the lines in which git says that its status leaves something out.
var gitSkipped = []string{"warning: could not open", "error: "}

// Git subcommands, in the order the lifecycle uses them.
const (
	cloneCmd    = "clone"
	fetchCmd    = "fetch"
	worktreeCmd = "worktree"
	revParseCmd = "rev-parse"

	configCmd      = "config"
	showRefCmd     = "show-ref"
	updateRefCmd   = "update-ref"
	checkoutCmd    = "checkout"
	symbolicRefCmd = "symbolic-ref"

	worktreeAdd    = "add"
	worktreeRemove = "remove"
	worktreePrune  = "prune"

	bareFlag     = "--bare"
	detachFlag   = "--detach"
	forceFlag    = "--force"
	verifyFlag   = "--verify"
	branchFlag   = "-b"
	deleteFlag   = "-d"
	quietFlag    = "-q"
	shortFlag    = "--short"
	pruneFlag    = "--prune"
	porcelainArg = "--porcelain"
	statusCmd    = "status"

	// Reading every uncommitted file whatever the user's own settings say, and without
	// taking a lock an agent may want.
	noOptionalLocksFlag = "--no-optional-locks"
	porcelainV2Flag     = "--porcelain=v2"
	nulFlag             = "-z"
	allUntrackedFlag    = "--untracked-files=all"
	noRenamesFlag       = "--no-renames"
	configFlag          = "-c"
	noMonitorConfig     = "core.fsmonitor=false"
	everySubmoduleFlag  = "--ignore-submodules=none"
	englishEnv          = "LC_ALL=C"
	ceilingEnv          = "GIT_CEILING_DIRECTORIES="

	quietLongFlag = "--quiet"

	relativePathsFlag = "--relative-paths"
	// gitUsageExit is how git rejects a flag it does not know, in any language.
	gitUsageExit = 129

	// Measuring a session branch against the branch it was cut from. Two dots
	// asks what one ref has that the other does not; three asks the same since
	// their merge base, so a base branch that has moved on is not counted as
	// the session's work.
	revListCmd         = "rev-list"
	diffCmd            = "diff"
	countFlag          = "--count"
	numstatFlag        = "--numstat"
	headRef            = "HEAD"
	rangeSeparator     = ".."
	mergeBaseSeparator = "..."

	// binaryMarker is --numstat's placeholder for a binary file's line counts.
	binaryMarker = "-"

	// progressFlag is not optional once stderr is a pipe: git reports progress
	// only to a terminal unless asked in so many words.
	progressFlag = "--progress"

	// fetchRefspecKey and fetchRefspec map origin's heads to remote-tracking refs
	// only. A literal --mirror refspec (+refs/*:refs/*) would let --prune delete
	// session branches under refs/heads/*.
	fetchRefspecKey = "remote.origin.fetch"
	fetchRefspec    = "+refs/heads/*:refs/remotes/origin/*"

	// localBranchRef addresses a branch qrouton created in the mirror.
	localBranchRef = "refs/heads/"

	// remoteBranchRef addresses a branch as the mirror's fetch left it.
	remoteBranchRef = "refs/remotes/origin/"
)

// Reading git's progress off a pipe. Nothing is printed from here any more:
// mirroring and fetching are slow enough that silence reads as a hang, so they
// report through Progress events and the caller draws them.
const (
	// progressChunkBytes is one read of git's stderr. Its updates are a few
	// dozen bytes each, so this holds several and the newest is the one drawn.
	progressChunkBytes = 4096

	// progressTailLimit caps what is retained to explain a failure — enough for
	// a host-key or auth message, not a whole clone's chatter.
	progressTailLimit = 4096

	// progressEmitInterval rate-limits reports to something an eye can follow;
	// a small repository otherwise produces a few hundred in a fraction of a
	// second. Phase changes and 100% ignore it.
	progressEmitInterval = 100 * time.Millisecond
	progressComplete     = 100
)

// repoStatTimeout bounds one git invocation inside RepoStats, so a wedged git
// cannot hang the caller.
const repoStatTimeout = 5 * time.Second

// gitNoPromptEnv stops git asking for credentials on a terminal nobody can see.
const gitNoPromptEnv = "GIT_TERMINAL_PROMPT=0"

// gitWaitDelay bounds the wait for git's output to close once git has exited
// or been killed.
const gitWaitDelay = 5 * time.Second

// The stall windows are variables so tests can shorten them.
var (
	gitFirstOutputStall = 2 * time.Minute
	gitOutputStall      = time.Minute
)

const (
	gitFirstOutputStallText = "it said nothing in its first %s"
	gitOutputStallText      = "it reported no progress for %s"
)

const (
	cloneFailedFormat = "Couldn’t clone: %s"
	fetchFailedFormat = "Couldn’t fetch: %s"

	// gitServerError starts a line the Git host wrote itself.
	gitServerError = "ERROR:"
)

// gitErrorPrefix is who is speaking, which the reader does not need.
var gitErrorPrefix = regexp.MustCompile(`^(?:(?:fatal|error|ERROR|ssh|git@[^:\s]+):\s*)+`)

// addressPattern takes everything up to a space, as a password may hold any other character.
var addressPattern = regexp.MustCompile(`\w+://\S+`)

const (
	// addressTrail is what git may write straight after an address.
	addressTrail  = `'":,;)].`
	addressHidden = "[hidden]"
)

// gitChatter starts lines that never say what went wrong.
var gitChatter = []string{
	"Cloning into",
	"Warning: Permanently added",
	"Please make sure you have the correct access rights",
	"and the repository exists",
}

// gitGeneralErrors start lines that only follow from an earlier one.
var gitGeneralErrors = []string{
	"Could not read from remote repository",
	"early EOF",
	"fetch-pack: invalid index-pack output",
}

// partialCloneSuffix marks a mirror still being cloned.
const partialCloneSuffix = ".partial"

const worktreeCleanupTimeout = 10 * time.Second

// Session slugs use a short entropy suffix to avoid collisions without making
// paths and branches cumbersome.
const sessionEntropyBytes = 2 // 4 hex characters

const missingThoughtsRootNotice = "qrouton: the %q thoughts root at %s is missing, so this session's thoughts are in the default root instead. Tell the user in your first message."

// scaffoldDirs sit under thoughts/shared, a symlink into the thoughts root, so documents outlive the session.
var scaffoldDirs = func() []string {
	var out []string
	for _, k := range kinds.Templated() {
		out = append(out, k.Dir)
	}
	return out
}()
