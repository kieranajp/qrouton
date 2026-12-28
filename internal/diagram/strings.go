package diagram

// A fence qrouton will render: at least three backticks or tildes, indented
// under four columns, whose info string starts with exactly this word.
const (
	fenceInfo      = "d2"
	fenceBacktick  = '`'
	fenceTilde     = '~'
	minFenceLength = 3
	maxFenceIndent = 4
	// CommonMark measures indent in columns; a tab advances to the next multiple.
	tabStop = 4
)

// Names and schemes the guard reads out of the rendered SVG.
const (
	dataScheme     = "data:"
	httpScheme     = "http:"
	httpsScheme    = "https:"
	fragmentPrefix = "#"

	anchorElement        = "a"
	imageElement         = "image"
	useElement           = "use"
	scriptElement        = "script"
	foreignObjectElement = "foreignobject"
	directive            = "a document type declaration"

	hrefAttribute = "href"
	eventPrefix   = "on"
	dataPrefix    = "data-"
	xmlnsSpace    = "xmlns"
)

// The names d2 keeps the bundled families under, and the files behind them.
const (
	fontDirectory = "fonts/"

	textFamily   = "Inter"
	textRegular  = "Inter-Regular.ttf"
	textItalic   = "Inter-Italic.ttf"
	textSemiBold = "Inter-SemiBold.ttf"

	monoFamily   = "JetBrainsMono"
	monoRegular  = "JetBrainsMono-Regular.ttf"
	monoSemiBold = "JetBrainsMono-SemiBold.ttf"
)

// accentClass is the class an author puts on the one shape to look at. The
// source never has to define it.
const accentClass = "accent"

// d2's own names for the fixed-width family and for a formula.
const (
	monoFont = "mono"
	latex    = "latex"
)

const svgClose = "</svg>"

// Why a diagram was refused. Each names the construct rather than the rule, so
// the line the page prints beside the code says what to change.
const (
	embeddedScriptError   = "diagram contains a script or an event handler"
	embeddedMarkupError   = "diagram embeds HTML; |md| blocks are not rendered"
	remoteImageError      = "diagram fetches a remote image; icons must be inline"
	unsafeLinkError       = "diagram links to something other than http or https"
	malformedError        = "diagram output is not well-formed XML"
	unknownConstructError = "diagram contains markup qrouton does not render"
	unknownElementError   = "diagram contains an element qrouton does not render: "
	unknownAttributeError = "diagram carries an attribute qrouton does not allow: "
	timedOutError         = "diagram took too long to lay out"
	panickedError         = "diagram could not be drawn"
	noRulerError          = "text measurement is unavailable"
)
