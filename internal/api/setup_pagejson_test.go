package api

import (
	"encoding/json"
	"path/filepath"
	"testing"

	"github.com/kieranajp/qrouton/internal/api/pagetest"
	"github.com/kieranajp/qrouton/internal/core"
)

// Catches a schema edit to a setup message that changes a key or value the
// page reads or sends. Each golden was written from the Go type the message
// replaced, so a later edit fails until its golden changes in review.
func TestEverySetupMessagePageJSONMatchesItsFrozenGolden(t *testing.T) {
	for name, value := range map[string]any{
		"SettingsView":      filled[core.SettingsView](),
		"SettingsInput":     filled[core.SettingsInput](),
		"SaveResult":        filled[core.SaveResult](),
		"GitHubStatus":      filled[core.GitHubStatus](),
		"LinearView":        filled[core.LinearView](),
		"FirstRunInput":     filled[core.FirstRunInput](),
		"FirstRunResult":    filled[core.FirstRunResult](),
		"PickerFields":      filled[core.PickerFields](),
		"PickerInput":       filled[core.PickerInput](),
		"DraftInput":        filled[core.DraftInput](),
		"TicketFields":      filled[core.TicketFields](),
		"AssemblySeed":      filled[core.AssemblySeed](),
		"BranchList":        filled[core.BranchList](),
		"PlacementView":     filled[core.PlacementView](),
		"ProfilesView":      filled[core.ProfilesView](),
		"ProfileInput":      filled[core.ProfileInput](),
		"ProfileSuggestion": filled[core.ProfileSuggestion](),
		"ProfileStatus":     filled[core.ProfileStatus](),
	} {
		t.Run(name, func(t *testing.T) {
			got, err := json.Marshal(value)
			if err != nil {
				t.Fatal(err)
			}
			pagetest.Golden(t, filepath.Join("testdata", "pagejson", name+".json"), got)
		})
	}
}
