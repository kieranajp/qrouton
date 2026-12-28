// Command draw prints the diagrams of the Markdown it reads.
package main

import (
	"context"
	"encoding/json"
	"io"
	"log"
	"os"

	"github.com/kieranajp/qrouton/internal/diagram"
)

func main() {
	text, err := io.ReadAll(os.Stdin)
	if err != nil {
		log.Fatal(err)
	}
	renderer := diagram.New(diagram.DefaultTimeout)
	defer renderer.Close()
	type drawn struct {
		Line       int
		SVG, Error string
	}
	results := []drawn{}
	for _, fence := range diagram.Scan(string(text)) {
		result := renderer.Render(context.Background(), fence)
		one := drawn{Line: result.Line, SVG: result.SVG}
		if result.Err != nil {
			one.Error = result.Err.Error()
		}
		results = append(results, one)
	}
	if err := json.NewEncoder(os.Stdout).Encode(results); err != nil {
		log.Fatal(err)
	}
}
