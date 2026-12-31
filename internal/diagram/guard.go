package diagram

import (
	"encoding/xml"
	"errors"
	"fmt"
	"io"
	"strings"
)

// guard refuses a drawing the window would show with a part silently left out,
// or could not read at all.
func guard(svg string) error {
	decoder := xml.NewDecoder(strings.NewReader(svg))
	for {
		token, err := decoder.Token()
		if errors.Is(err, io.EOF) {
			return nil
		}
		if err != nil {
			return phrased{message: malformedError, err: fmt.Errorf("%w: %w", ErrMalformedSVG, err)}
		}
		start, ok := token.(xml.StartElement)
		if !ok {
			continue
		}
		switch start.Name.Local {
		case foreignObjectElement:
			return ErrEmbeddedMarkup
		case imageElement:
			for _, attr := range start.Attr {
				if attr.Name.Local == hrefAttribute && !strings.HasPrefix(attr.Value, dataScheme) {
					return ErrRemoteImage
				}
			}
		}
	}
}
