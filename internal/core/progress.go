package core

import (
	"log"

	"github.com/kieranajp/qrouton/internal/session"
)

// progressTo emits each step it is told about as assembly progress for slug, and logs
// what git printed when a clone or fetch fails.
func progressTo(events Events, slug string) session.ProgressFunc {
	return func(p session.Progress) {
		if detail := session.GitDetail(p.Err); detail != "" {
			log.Printf(mirrorFailedLogFormat, slug, detail)
		}
		events.AssemblyProgress(newProgressEvent(slug, p))
	}
}
