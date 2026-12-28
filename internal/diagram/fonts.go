package diagram

import (
	"embed"
	"fmt"
	"sync"

	"github.com/d2lang/d2/d2renderers/d2fonts"
)

// The licences travel with the fonts into every binary that carries them.
//
//go:embed fonts
var fontFiles embed.FS

type families struct {
	text *d2fonts.FontFamily
	mono *d2fonts.FontFamily
}

// A ruler only knows the families that exist when it is made, so call this
// before making one. d2 keeps them in a process-wide list, hence once.
var fonts = sync.OnceValues(func() (families, error) {
	text, err := family(textFamily, textRegular, textItalic, textSemiBold)
	if err != nil {
		return families{}, err
	}
	// JetBrains Mono has no bundled italic. Without a face here d2 would
	// fall back to a proportional one.
	mono, err := family(monoFamily, monoRegular, monoRegular, monoSemiBold)
	if err != nil {
		return families{}, err
	}
	return families{text: text, mono: mono}, nil
})

func family(name, regular, italic, semiBold string) (*d2fonts.FontFamily, error) {
	var faces [3][]byte
	for at, file := range []string{regular, italic, semiBold} {
		face, err := fontFiles.ReadFile(fontDirectory + file)
		if err != nil {
			return nil, fmt.Errorf("%w: %w", ErrNoRuler, err)
		}
		faces[at] = face
	}
	made, err := d2fonts.AddFontFamily(name, faces[0], faces[1], faces[2], faces[2])
	if err != nil {
		return nil, fmt.Errorf("%w: %w", ErrNoRuler, err)
	}
	return made, nil
}
