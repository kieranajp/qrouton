package diagram

import (
	"github.com/d2lang/d2/d2target"

	"github.com/kieranajp/qrouton/internal/theme"
)

// paletteRevision is part of every cache key: editing the look invalidates
// rendered SVG rather than leaving the old one on screen.
const paletteRevision = "2"

// neutralDefaultTheme is d2 theme 0, the only stock theme an override can
// repaint completely: the others force caps-lock labels and container dots.
const neutralDefaultTheme = int64(0)

// The look boards' own shades, which sit outside the Catppuccin ramp.
const (
	boxFill   = "#34384d"
	boxCrust  = "#0f111b"
	boxName   = "#edf0fe"
	boxDetail = "#c2c9ea"

	accentFill   = theme.Peach
	accentCrust  = "#b8764f"
	accentName   = "#1c1e2d"
	accentDetail = "#4d2c1c"

	lineColour     = "#7b819b"
	containerLabel = "#a1a8c5"
	raisedFill     = "#44485f"
	groupFill      = boxFill + "80"
	groupLabelFill = "#25293a"
	noColour       = "transparent"
)

// containerFills lightens one shade a level. Deeper levels alternate the last
// two, so a container never matches the one around it.
var containerFills = []string{"#1d2031", "#26293c", "#2f3247"}

// overrides colours whatever restyle leaves alone, such as arrowhead labels and
// legend icons. The neutral ramp runs ink to ground: N1 lightest, N7 darkest.
func overrides() *d2target.ThemeOverrides {
	return &d2target.ThemeOverrides{
		N1: ptr(boxName),
		N2: ptr(boxDetail),
		N3: ptr(containerLabel),
		N4: ptr(lineColour),
		N5: ptr(raisedFill),
		N6: ptr(boxFill),
		N7: ptr(containerFills[1]),

		B1: ptr(lineColour),
		B2: ptr(lineColour),
		B3: ptr(raisedFill),
		B4: ptr(containerFills[0]),
		B5: ptr(containerFills[1]),
		B6: ptr(boxFill),

		AA2: ptr(theme.Green),
		AA4: ptr(boxFill),
		AA5: ptr(boxFill),

		AB4: ptr(boxFill),
		AB5: ptr(boxFill),
	}
}

func ptr[T any](value T) *T { return &value }
