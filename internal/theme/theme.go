// Package theme holds the colours that a drawn diagram uses, and the names of
// those a session sticker may take.
package theme

import "slices"

// Catppuccin Macchiato, from https://github.com/catppuccin/catppuccin.
const (
	Base  = "#24273a"
	Blue  = "#8aadf4"
	Green = "#a6da95"
	Peach = "#f5a97f"
)

var stickerColours = []string{"blue", "sapphire", "teal", "green", "yellow", "orange", "red", "maroon", "pink", "mauve", "lavender", "grey"}

// StickerColours are the colours a session sticker may take.
func StickerColours() []string { return slices.Clone(stickerColours) }
