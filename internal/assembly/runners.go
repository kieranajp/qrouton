package assembly

import "github.com/kieranajp/qrouton/internal/config"

// Runner is one coding agent on one account as the agent step offers it.
// Installed means launch resolved a path for it; main.go maps launch's own rows
// onto these so nothing here imports launch. An empty Profile is the runner's
// default account.
type Runner struct {
	ID           string `json:"id"`
	Label        string `json:"label"`
	Profile      string `json:"profile"`
	ProfileLabel string `json:"profileLabel"`
	Installed    bool   `json:"installed"`
	// DefaultCommand is what starts the runner without an override.
	DefaultCommand []string `json:"-"`
}

// Installed keeps only the runners that can actually be started, which is what
// "only agents found on your PATH are listed" means.
func Installed(runners []Runner) []Runner {
	out := make([]Runner, 0, len(runners))
	for _, r := range runners {
		if r.Installed {
			out = append(out, r)
		}
	}
	return out
}

// WithProfiles lists each runner's default row, then one row per named profile
// in config order.
func WithProfiles(runners []Runner, profiles map[string][]config.RunnerProfile) []Runner {
	out := make([]Runner, 0, len(runners))
	for _, r := range runners {
		out = append(out, r)
		for _, profile := range profiles[r.ID] {
			row := r
			row.Profile, row.ProfileLabel = profile.ID, profile.Label
			out = append(out, row)
		}
	}
	return out
}
