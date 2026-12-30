//! What a window knows of one bug report. Nothing here needs a connection.

use qrouton_rpc::v1::{BugReport, BugReportPreview};

pub(super) const PENDING: &str = "pending";
const POSTING: &str = "posting";
pub(super) const CANCELLED: &str = "cancelled";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Call {
    /// Numbered, so that only the last one asked for counts.
    Load(u64),
    Cancel,
    Confirm,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Step {
    Loading,
    Pending,
    Cancelling,
    /// The daemon was asked to create the issue, and nobody knows whether it heard.
    Sent,
    Posting,
    /// The issue may exist.
    Unknown,
    Finished,
    Failed(String),
}

/// What closing the form does.
#[derive(Debug, PartialEq)]
pub(super) enum Close {
    Call(Call),
    /// The outcome has been read when this is true.
    Now(bool),
    Wait,
}

pub(super) struct Review {
    pub slug: String,
    pub id: String,
    pub step: Step,
    pub preview: Option<BugReportPreview>,
    /// The status that the session last gave for this report.
    seen: String,
    loads: u64,
}

impl Review {
    pub fn new(slug: String, id: String, seen: String) -> Self {
        Self {
            slug,
            id,
            step: Step::Loading,
            preview: None,
            seen,
            loads: 0,
        }
    }

    pub fn load(&mut self) -> Call {
        self.loads += 1;
        Call::Load(self.loads)
    }

    pub fn loaded(&mut self, load: u64, result: Result<BugReportPreview, String>) {
        if load != self.loads {
            return;
        }
        let preview = match result {
            Ok(preview) => preview,
            Err(message) => {
                self.step = match &self.step {
                    Step::Posting | Step::Unknown => Step::Unknown,
                    step @ (Step::Sent | Step::Cancelling | Step::Finished) => step.clone(),
                    _ => Step::Failed(message),
                };
                return;
            }
        };
        let status = preview.report.clone().unwrap_or_default().status;
        self.step = match status.as_str() {
            PENDING if matches!(self.step, Step::Sent | Step::Cancelling) => self.step.clone(),
            // The reply to Cancel is on its way, and closes the form.
            CANCELLED if self.step == Step::Cancelling => Step::Cancelling,
            PENDING => Step::Pending,
            POSTING => Step::Posting,
            _ => Step::Finished,
        };
        self.preview = Some(preview);
    }

    /// Follows the status that the session gives, which another window may have changed.
    pub fn noticed(&mut self, status: &str) -> Option<Call> {
        if self.seen == status {
            return None;
        }
        self.seen = status.into();
        (self.step != Step::Finished).then(|| self.load())
    }

    pub fn can_create(&self) -> bool {
        self.step == Step::Pending && self.preview.is_some() && self.seen == PENDING
    }

    pub fn create(&mut self) -> Option<Call> {
        self.can_create().then(|| {
            self.step = Step::Sent;
            // One already asked for would say that the report is still pending.
            self.loads += 1;
            Call::Confirm
        })
    }

    pub fn confirmed(&mut self, result: Result<BugReport, String>) -> Option<Call> {
        if self.step != Step::Sent {
            return None;
        }
        match result {
            Ok(report) if report.status != PENDING => self.answered(report),
            _ => self.step = Step::Unknown,
        }
        // The session may have given the outcome before this reply came.
        let over = !matches!(self.seen.as_str(), PENDING | POSTING);
        (self.step == Step::Posting && over).then(|| self.load())
    }

    /// Returns whether the report is cancelled, so that there is nothing left to read.
    pub fn cancelled(&mut self, result: Result<BugReport, String>) -> bool {
        if self.step != Step::Cancelling {
            return false;
        }
        match result {
            Ok(report) if report.status == CANCELLED => return true,
            Ok(report) => self.answered(report),
            Err(message) => self.step = Step::Failed(message),
        }
        false
    }

    fn answered(&mut self, report: BugReport) {
        self.step = if report.status == POSTING {
            Step::Posting
        } else {
            Step::Finished
        };
        if let Some(preview) = &mut self.preview {
            preview.report = Some(report);
        }
    }

    pub fn close(&mut self) -> Close {
        match self.step {
            Step::Pending => {
                self.step = Step::Cancelling;
                Close::Call(Call::Cancel)
            }
            Step::Cancelling | Step::Sent => Close::Wait,
            Step::Finished => Close::Now(true),
            Step::Loading | Step::Posting | Step::Unknown | Step::Failed(_) => Close::Now(false),
        }
    }

    /// The connection or the session has gone. Returns whether there is still something to
    /// say, which there is once an issue was asked for.
    pub fn lost(&mut self) -> bool {
        self.loads += 1;
        match self.step {
            Step::Sent | Step::Posting | Step::Unknown => self.step = Step::Unknown,
            Step::Finished => (),
            _ => return false,
        }
        true
    }

    /// Whether nothing has been asked of GitHub, as far as this window knows.
    pub fn open(&self) -> bool {
        matches!(self.step, Step::Loading | Step::Pending | Step::Cancelling)
    }

    pub fn creating(&self) -> bool {
        matches!(self.step, Step::Sent | Step::Posting)
    }

    pub fn url(&self) -> Option<&str> {
        let report = self.preview.as_ref()?.report.as_ref()?;
        (self.step == Step::Finished && report.url.starts_with("https://")).then_some(&report.url)
    }
}
