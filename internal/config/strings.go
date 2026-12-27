package config

const (
	// appDirName is the directory qrouton owns inside each XDG base directory.
	appDirName = "qrouton"

	configFileName     = "config.json"
	clientFileName     = "client.json"
	clientHostsKey     = "hosts"
	clientFileMode     = 0o600
	cacheFileName      = "repos.json"
	pullsCacheFileName = "pulls.json"
	webglLogFileName   = "webgl.jsonl"

	browserTokenFileName = "browser-token"
	browserTokenFileMode = 0o600
	browserTokenBytes    = 32
	// browserTokenReadLimit is well past a token and its newline, so a huge file is not read whole.
	browserTokenReadLimit = 4096
	// browserTokenForbiddenBits are the permissions group and others must not hold on the token file.
	browserTokenForbiddenBits = 0o077

	// XDG bases, with the fallbacks the design pinned. Not os.UserConfigDir: on
	// darwin that is ~/Library/Application Support, and qrouton follows XDG on
	// every platform so one config path documents them all.
	configHomeEnvVar   = "XDG_CONFIG_HOME"
	cacheHomeEnvVar    = "XDG_CACHE_HOME"
	homeDirEnvVar      = "HOME"
	configHomeFallback = ".config"
	cacheHomeFallback  = ".cache"

	// Runtime overrides, for scripting and for tests.
	rootEnvVar = "QROUTON_ROOT"
	orgsEnvVar = "QROUTON_ORGS"

	orgSeparator = ","
	envAssign    = "="

	homePrefix = "~"
	homeSlash  = homePrefix + "/"

	dirMode  = 0o755
	fileMode = 0o644
)

const (
	// defaultRoot is where sessions live when config.json names no root, so a
	// launch never has to stop and ask. Mirrors go under <root>/.mirrors.
	defaultRoot = "~/work"

	DefaultThoughtsID = "default"

	UIScaleMin     = 80
	UIScaleMax     = 150
	UIScaleStep    = 10
	UIScaleDefault = 100

	BrowserStartDefaultPort = 7477
	BrowserStartDefaultMode = "rpi"
)

// Session manifests written before stickers were user-defined carry these ids,
// so the derived list keeps them.
const (
	LegacyStickerStar        = "star"
	LegacyStickerBookmark    = "bookmark"
	LegacyStickerQuestion    = "question"
	LegacyStickerExclamation = "exclamation"
)

var stickerSymbols = []string{"star", "bookmark", "question", "exclamation", "dot", "square", "diamond", "triangle", "heart", "bolt", "flag", "check", "cross", "pause"}

const (
	fingerprintFieldJoin = "\x00"
	fingerprintOrgJoin   = ","
	fingerprintEntryJoin = "\n"
	fingerprintBytes     = 8
)
