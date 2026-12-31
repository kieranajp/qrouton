package core

import (
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/placement"
	"github.com/kieranajp/qrouton/internal/session"
)

// The events the overlay listens to. Their domain originals carry an error and
// no tags, so neither is emittable as written: an error marshals to {} and an
// untagged field reaches the page under its Go name.

// RefreshEvent is one owner's place in a repository refresh. Every event carries
// the generation it belongs to, because events broadcast process-wide and a
// superseded refresh's events are still in flight.
type RefreshEvent struct {
	Generation int           `json:"generation"`
	Owner      string        `json:"owner"`
	State      string        `json:"state"`
	Repos      []github.Repo `json:"repos,omitempty"`
	Error      string        `json:"error,omitempty"`
}

func newRefreshEvent(generation int, msg github.RefreshMsg) RefreshEvent {
	return RefreshEvent{
		Generation: generation,
		Owner:      msg.Owner,
		State:      string(msg.State),
		Repos:      msg.Repos,
		Error:      errorText(msg.Err),
	}
}

// ProgressEvent is one step of one session's assembly, named by the slug it
// belongs to so a page ignores another session's.
type ProgressEvent struct {
	Session string `json:"session"`
	Step    string `json:"step"`
	Status  string `json:"status"`
	Repo    string `json:"repo,omitempty"`
	Role    string `json:"role,omitempty"`
	Phase   string `json:"phase,omitempty"`
	Percent int    `json:"percent"`
	Error   string `json:"error,omitempty"`
}

func newProgressEvent(slug string, p session.Progress) ProgressEvent {
	event := ProgressEvent{
		Session: slug,
		Step:    string(p.Step),
		Status:  string(p.Status),
		Role:    string(p.Role),
		Phase:   p.Phase,
		Percent: p.Percent,
		Error:   errorText(p.Err),
	}
	if p.Repo != nil {
		event.Repo = p.Repo.ID()
	}
	return event
}

func errorText(err error) string {
	if err == nil {
		return ""
	}
	return err.Error()
}

// The setup messages core builds and takes hold these other packages' types.

func stickerMessages(stickers []config.Sticker) []*qroutonv1.Sticker {
	out := make([]*qroutonv1.Sticker, len(stickers))
	for i, s := range stickers {
		out[i] = &qroutonv1.Sticker{Id: s.ID, Colour: s.Colour, Symbol: s.Symbol, Label: s.Label}
	}
	return out
}

func stickersFrom(stickers []*qroutonv1.Sticker) []config.Sticker {
	out := make([]config.Sticker, len(stickers))
	for i, s := range stickers {
		out[i] = config.Sticker{ID: s.GetId(), Colour: s.GetColour(), Symbol: s.GetSymbol(), Label: s.GetLabel()}
	}
	return out
}

func int32s(values []int) []int32 {
	out := make([]int32, len(values))
	for i, v := range values {
		out[i] = int32(v)
	}
	return out
}

func placementRoot(r placement.Root) *qroutonv1.PlacementRoot {
	return &qroutonv1.PlacementRoot{Id: r.ID, Path: r.Path}
}

func placementItems(items []placement.Item) []*qroutonv1.PlacementItem {
	out := make([]*qroutonv1.PlacementItem, len(items))
	for i, item := range items {
		out[i] = &qroutonv1.PlacementItem{Slug: item.Slug, Name: item.Name, State: string(item.State),
			Reason: string(item.Reason), Detail: item.Detail, From: placementRoot(item.From), To: placementRoot(item.To), BothExist: item.BothExist}
	}
	return out
}
