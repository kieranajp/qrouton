package desktop

import (
	"time"

	"github.com/kieranajp/qrouton/internal/github"
)

const (
	applicationName        = "qrouton"
	applicationDescription = "qrouton workbench"

	mainWindowName   = "conversation"
	mainWindowTitle  = "qrouton"
	titleSeparator   = " — "
	hostSeparator    = ": "
	mainWindowWidth  = 1100
	mainWindowHeight = 760

	notesWindowName   = "presenter-notes"
	notesWindowTitle  = "Speaker notes"
	notesWindowWidth  = 520
	notesWindowHeight = 720

	sessionUnloadLabel   = "Unload"
	sessionUnloadFailed  = "Session could not be unloaded"
	sessionShowFailed    = "Session could not be opened"
	sessionReorderFailed = "Session could not be moved"

	sessionSwitchProfileLabel        = "Switch profile"
	sessionSwitchProfileFailed       = "Profile could not be switched"
	sessionSwitchProfileNeedsMessage = "Send one message, then switch profile"
	profileCurrentMeta               = "current"
	profileDefaultLabel              = "Default"

	// The page URL is a directory: http.FileServer 301-redirects
	// /index.html to /, and the webview does not follow the redirect.
	frontendRoot = "/"

	inspectQuery = "inspect"

	// A directory too, for the redirect frontendRoot dodges.
	notesRoot = "/notes/"

	assetRoot = "assets"

	staleFrontendError         = "workbench frontend is stale; run make front before building qrouton"
	staleFrontendBindingFormat = "%w: built pages do not call %s"

	// frontendSource is where the pages are written, not where they are built.
	frontendSource = "frontend/src/"

	rootPath          = "/"
	contentTypeHeader = "Content-Type"

	// deckAssetPath leads a deck's own media, addressed by the per-window token
	// that follows it. Window ids are sequential and never appear in a URL.
	deckAssetPath = "/deck/"

	// Served live so a new window paints at the stored scale on its first frame.
	uiScalePath      = "/tokens/scale.css"
	uiScaleCSSFormat = ":root { --ui-scale: %s; }\n"
)

// Events the Go side emits at the pages; a window's or a conversation's own id
// is appended so each page hears only its own stream.
const (
	presenterNotesEvent  = "presenter:notes"
	presenterClosedEvent = "presenter:closed"

	updateEvent = "update:status"

	ollamaEvent          = "ollama:status"
	dashboardEvent       = "dashboard:update"
	chromeEvent          = "chrome:update"
	agentTreeEvent       = "agents:tree:"
	ptyDataEvent         = "pty:data:"
	ptyExitEvent         = "pty:exit:"
	windowDataEvent      = "window:data:"
	terminalControlEvent = "terminal:control:"
	windowExitEvent      = "window:exit:"
	windowDiagramEvent   = "window:diagram:"
	windowContentEvent   = "window:content:"
	windowsEvent         = "window:open"

	reposRefreshEvent      = "repos:refresh"
	assemblyProgressEvent  = "assembly:progress"
	assemblyRequestedEvent = "assembly:requested"
	orgsChangedEvent       = "orgs:changed"
	uiScaleEvent           = "ui:scale"
	machineEvent           = "machine:view"
)

// resubscribeDelay paces the translator's resubscribes, so a stream that keeps
// ending cannot spin.
const resubscribeDelay = 50 * time.Millisecond

// resyncLogFormat notes a resubscribe that came back too late to resume.
const resyncLogFormat = "event stream: resumed past the backlog at seq %d; events were missed"

const (
	revivingLogFormat     = "daemon: gone; finding or starting another, attempt %d of %d"
	reviveFailedLogFormat = "daemon: %v"

	alertTitle              = applicationName
	incompatibleDaemonAlert = "This window belongs to a different version of qrouton than the workbench now running. Close it and open qrouton again."
	crashingDaemonAlert     = "The workbench keeps stopping, so this window has given up starting it. Its log is beside this window's. Open qrouton again to retry."
	stoppedDaemonAlert      = "The qrouton daemon was stopped, so nothing in this window is live. Open qrouton again to start it."
	failedDaemonAlert       = "The workbench stopped and could not be started again. Open qrouton again to retry.\n\n"
)

const (
	hostLostFormat     = "Lost the connection to %s. Trying again…"
	hostSlowFormat     = "%s did not answer in time"
	hostMismatchFormat = "The qrouton on %s cannot talk to this one: %s. Upgrade the one with the lower number"
)

// streamEndedLogFormat is written once until a stream delivers again.
const streamEndedLogFormat = "event stream: ended, subscribing again: %v"

const regainLogFormat = "event stream: cannot drive terminal %s again: %v"

const inputLostLogFormat = "terminal %s: input dropped: %v"

const reattachLogFormat = "event stream: cannot list terminals to attach again: %v"

const answerLogFormat = "capability: cannot answer the core: %v"

const (
	// openTextGrace is how long OpenText waits for an opener to answer. One that
	// fails says so well within it; one still running stays with its editor.
	openTextGrace = 2 * time.Second
	// openerOutputLimit bounds what OpenText keeps of an opener's output.
	openerOutputLimit = 64 << 10
)

const viewMenuLabel = "View"

const (
	// updateInterval paces the release check; updateCheckTimeout bounds each one.
	updateInterval     = 6 * time.Hour
	updateCheckTimeout = 10 * time.Second
)

const (
	updateEndpoint        = github.APIBaseDefault + "/repos/" + github.IssueRepository + "/releases/latest"
	updateFallbackURL     = github.WebBase + "/" + github.IssueRepository + "/releases/latest"
	updateBrewCommand     = "brew upgrade --cask qrouton"
	updateUserAgentHeader = "User-Agent"
	updateUserAgentPrefix = "qrouton/"
)

var deckExtraMediaTypes = map[string]string{
	".svg":  "image/svg+xml",
	".webm": "video/webm",
}

const (
	galleryLabel             = "GALLERY"
	galleryAssetPath         = "/gallery/"
	cacheControlHeader       = "Cache-Control"
	cacheControlNoStore      = "no-store"
	contentTypeOptionsHeader = "X-Content-Type-Options"
	contentTypeNoSniff       = "nosniff"
)

const (
	switcherLabel     = "Switch session"
	switcherSearch    = "Search sessions"
	switcherClose     = "Close session picker"
	switcherEmpty     = "No sessions available"
	switcherNoMatches = "No matching sessions"
	switcherOpening   = "Opening…"
	switcherFailed    = "Session could not be opened. Try again."
	switcherCurrent   = "Current"
	switcherResults   = "sessions"
	switcherHelp      = "Arrow keys choose · Enter open · Esc close"
)
