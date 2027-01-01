package api

import (
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/workbench"
)

func surfaces(s core.Surfaces) *qroutonv1.Surfaces {
	out := &qroutonv1.Surfaces{Session: s.Session, Selected: s.Selected}
	for _, tab := range s.Tabs {
		out.Tabs = append(out.Tabs, &qroutonv1.Tab{
			Id:          tab.ID,
			Label:       tab.Label,
			Badge:       tab.Badge,
			Icon:        string(tab.Icon),
			Kind:        tab.Kind,
			Status:      tab.Status,
			Pinned:      tab.Pinned,
			Artifact:    tab.Artifact,
			ExitCode:    tab.ExitCode,
			Stopped:     tab.Stopped,
			CommandName: tab.CommandName,
			Source:      tab.Source,
			Gallery:     tab.Gallery,
			Format:      string(tab.Format),
			Deck:        tab.Deck,
		})
	}
	return out
}

func viewportReport(r *qroutonv1.ViewportReport) core.ViewportReport {
	out := core.ViewportReport{Epoch: uint64(r.GetEpoch()), Seq: r.GetSeq(), Available: r.GetAvailable(), Selected: r.GetSelected(),
		Intervals: make([]workbench.LineInterval, 0, len(r.GetIntervals()))}
	for _, interval := range r.GetIntervals() {
		out.Intervals = append(out.Intervals, workbench.LineInterval{Line: int(interval.GetLine()), To: int(interval.GetTo())})
	}
	return out
}

func assetSelection(s workbench.AssetSelection) *qroutonv1.AssetSelection {
	return &qroutonv1.AssetSelection{CurrentIndex: int32(s.CurrentIndex), Count: int32(s.Count), Revision: uint32(s.Revision)}
}
