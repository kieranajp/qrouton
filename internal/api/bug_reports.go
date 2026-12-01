package api

import (
	"context"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/workbench"
)

type bugReportService struct {
	qroutonv1.UnimplementedBugReportServiceServer
	reports *core.BugReports
}

func (b *bugReportService) Load(_ context.Context, req *qroutonv1.BugReportServiceLoadRequest) (*qroutonv1.BugReportServiceLoadResponse, error) {
	preview, err := b.reports.Load(req.GetSlug(), req.GetRequestId())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.BugReportServiceLoadResponse{Preview: bugReportPreview(preview)}, nil
}

func (b *bugReportService) Cancel(_ context.Context, req *qroutonv1.BugReportServiceCancelRequest) (*qroutonv1.BugReportServiceCancelResponse, error) {
	report, err := b.reports.Cancel(req.GetSlug(), req.GetRequestId())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.BugReportServiceCancelResponse{Report: bugReport(report)}, nil
}

func (b *bugReportService) Confirm(_ context.Context, req *qroutonv1.BugReportServiceConfirmRequest) (*qroutonv1.BugReportServiceConfirmResponse, error) {
	report, err := b.reports.Confirm(req.GetSlug(), req.GetRequestId())
	if err != nil {
		return nil, err
	}
	return &qroutonv1.BugReportServiceConfirmResponse{Report: bugReport(report)}, nil
}

func bugReportPreview(p core.BugReportPreview) *qroutonv1.BugReportPreview {
	return &qroutonv1.BugReportPreview{
		Report:         bugReport(p.Report),
		Title:          p.Title,
		Body:           p.Body,
		Destination:    p.Destination,
		ReviewLabel:    p.ReviewLabel,
		CreateLabel:    p.CreateLabel,
		CancelLabel:    p.CancelLabel,
		CloseLabel:     p.CloseLabel,
		UnknownMessage: p.UnknownMessage,
	}
}

func bugReport(r workbench.BugReport) *qroutonv1.BugReport {
	return &qroutonv1.BugReport{Id: r.ID, Status: r.Status, Message: r.Message, Url: r.URL, Number: int32(r.Number)}
}
