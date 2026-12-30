use super::{review::PENDING, *};
use crate::{assembly::tests::Bench, machine::Machine, strings};
use gpui::{TestAppContext, VisualTestContext};

pub(crate) const BODY: &str = "Reload leaves the old tab.\n\n![shot](https://example.com/shot.png)\n\
<!-- a comment -->\n\n    indented **bold**\n";

pub(crate) fn preview(status: &str, message: &str, body: &str) -> v1::BugReportPreview {
    let created = status == "created";
    v1::BugReportPreview {
        report: Some(v1::BugReport {
            id: "one".into(),
            status: status.into(),
            message: message.into(),
            url: if created {
                "https://github.com/kieranajp/qrouton/issues/12".into()
            } else {
                String::new()
            },
            number: if created { 12 } else { 0 },
        }),
        title: "Reload leaves a closed tab on screen".into(),
        body: body.into(),
        destination: "kieranajp/qrouton".into(),
        review_label: "Review bug report".into(),
        create_label: "Create issue".into(),
        cancel_label: "Cancel".into(),
        close_label: "Close".into(),
        unknown_message: "Check GitHub before trying again.".into(),
    }
}

pub(crate) fn queue(chrome: &mut v1::ChromeFields, status: &str) {
    chrome.bug_report_id = "one".into();
    chrome.bug_report_status = status.into();
    chrome.bug_report_label = "Review bug report".into();
}

impl Workbench {
    /// Opens the report in this window with a reply already in.
    pub(crate) fn sample_report(
        &mut self,
        reply: v1::BugReportPreview,
        creating: bool,
        cx: &mut Context<Self>,
    ) {
        self.open_report(cx);
        let dialog = self.reports.dialog.as_ref().unwrap();
        dialog.update(cx, |dialog, cx| {
            dialog.review.loaded(1, Ok(reply));
            if creating {
                dialog.read = true;
                dialog.create(cx);
            }
            cx.notify();
        });
    }
}

fn report(message: &str, status: &str) -> v1::BugReport {
    preview(status, message, "").report.unwrap()
}

/// A report on screen in full, waiting for an answer.
fn opened(cx: &mut TestAppContext) -> (Bench, &mut VisualTestContext) {
    let (bench, cx) = Bench::open(cx);
    bench.change(cx, |view| queue(&mut view.chrome, PENDING));
    click(cx, "review-bug-report");
    bench.draw(cx);
    act(&bench, cx, |dialog, _| {
        dialog.review.loaded(1, Ok(preview(PENDING, "", BODY)))
    });
    (bench, cx)
}

fn dialog(bench: &Bench, cx: &mut VisualTestContext) -> Option<Entity<Dialog>> {
    bench.root.read_with(cx, |w, _| w.reports.dialog.clone())
}

fn act(
    bench: &Bench,
    cx: &mut VisualTestContext,
    act: impl FnOnce(&mut Dialog, &mut Context<Dialog>),
) {
    dialog(bench, cx).expect("a report").update(cx, |d, cx| {
        act(d, cx);
        cx.notify();
    });
    bench.draw(cx);
}

fn calls(bench: &Bench, cx: &mut VisualTestContext) -> Vec<Call> {
    let dialog = dialog(bench, cx).expect("a report");
    dialog.read_with(cx, |dialog, _| dialog.calls.clone())
}

fn step(bench: &Bench, cx: &mut VisualTestContext) -> Step {
    let dialog = dialog(bench, cx).expect("a report");
    dialog.read_with(cx, |dialog, _| dialog.review.step.clone())
}

fn click(cx: &mut VisualTestContext, id: &'static str) {
    let at = cx.debug_bounds(id).unwrap_or_else(|| panic!("no {id}"));
    cx.simulate_click(at.center(), Default::default());
}

fn focused(cx: &mut VisualTestContext) -> String {
    let tree = cx.update(|window, cx| {
        window.draw(cx).clear(cx);
        window.debug_a11y_tree_json().unwrap()
    });
    let tree: serde_json::Value = serde_json::from_str(&tree).unwrap();
    let node = &tree["nodes"][tree["gpui_focus"].as_str().unwrap()];
    node["aria"]["label"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn press(cx: &mut VisualTestContext, key: &'static str) {
    cx.simulate_keystrokes(key);
    let keystroke = gpui::Keystroke::parse(key).unwrap();
    cx.simulate_event(gpui::KeyUpEvent { keystroke });
}

// Catches a report that interrupts typing, or opens itself.
#[gpui::test]
fn an_arriving_report_leaves_the_keyboard_alone(cx: &mut TestAppContext) {
    let (mut bench, cx) = Bench::open(cx);
    assert_eq!(bench.typed(cx), ["agent x"]);
    bench.change(cx, |view| queue(&mut view.chrome, PENDING));
    assert!(cx.debug_bounds("review-bug-report").is_some());
    assert!(dialog(&bench, cx).is_none());
    assert_eq!(bench.typed(cx), ["agent x"]);
    let shown = bench.sent.sizes()[0];
    bench.change(cx, |view| queue(&mut view.chrome, CANCELLED));
    assert!(cx.debug_bounds("review-bug-report").is_none());
    assert_ne!(bench.sent.sizes()[0], shown);
}

// Catches a public issue created by the key that opened the report, or by a second press of it.
#[gpui::test]
fn enter_on_an_opened_report_sends_nothing(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    bench.change(cx, |view| queue(&mut view.chrome, PENDING));
    cx.simulate_accessibility_activation();
    for step in 0.. {
        assert!(step < 60, "the key cannot be reached");
        press(cx, "f6");
        if focused(cx) == "Review bug report" {
            break;
        }
    }
    press(cx, "enter");
    bench.draw(cx);
    // Nothing is on screen yet, so there is nothing to agree to.
    click(cx, "bug-report-create");
    act(&bench, cx, |dialog, cx| {
        dialog.create(cx);
        dialog.review.loaded(1, Ok(preview(PENDING, "", BODY)));
    });
    assert_eq!(focused(cx), "Cancel");
    assert_eq!(calls(&bench, cx), [Call::Load(1)]);
    press(cx, "enter");
    assert_eq!(calls(&bench, cx), [Call::Load(1), Call::Cancel]);
    act(&bench, cx, |dialog, cx| dialog.create(cx));
    assert_eq!(calls(&bench, cx), [Call::Load(1), Call::Cancel]);
}

// Catches a report cancelled by someone who has not been shown it.
#[gpui::test]
fn escape_before_the_text_arrives_leaves_the_report_pending(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    bench.change(cx, |view| queue(&mut view.chrome, PENDING));
    click(cx, "review-bug-report");
    bench.draw(cx);
    let open = dialog(&bench, cx).unwrap();
    press(cx, "escape");
    bench.draw(cx);
    assert!(dialog(&bench, cx).is_none());
    open.read_with(cx, |open, _| assert_eq!(open.calls, [Call::Load(1)]));
    assert!(cx.debug_bounds("review-bug-report").is_some());
}

// Catches a form that says “Creating…” for good when the replies come out of order.
#[test]
fn an_outcome_given_before_the_reply_to_create_is_still_read() {
    let mut review = Review::new("first".into(), "one".into(), PENDING.into());
    review.load();
    review.loaded(1, Ok(preview(PENDING, "", BODY)));
    assert_eq!(review.create(), Some(Call::Confirm));
    assert_eq!(review.noticed("created"), Some(Call::Load(3)));
    review.loaded(3, Err("timed out".into()));
    let reply = Ok(report("Creating", "posting"));
    assert_eq!(review.confirmed(reply), Some(Call::Load(4)));
}

// Catches an issue created with an end that nobody scrolled to.
#[gpui::test]
fn create_waits_until_the_end_has_been_on_screen(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::open(cx);
    bench.change(cx, |view| queue(&mut view.chrome, PENDING));
    let long = "A line.\n".repeat(200);
    bench.root.update(cx, |w, cx| {
        w.sample_report(preview(PENDING, "", &long), false, cx)
    });
    bench.draw(cx);
    click(cx, "bug-report-create");
    act(&bench, cx, |dialog, cx| dialog.create(cx));
    assert_eq!(calls(&bench, cx), [Call::Load(1)]);
    for key in ["end", "home"] {
        press(cx, key);
        bench.draw(cx);
    }
    click(cx, "bug-report-create");
    assert_eq!(calls(&bench, cx), [Call::Load(1), Call::Confirm]);
}

// Catches text that is drawn as Markdown, cut short, or runs out of sight.
#[gpui::test]
fn the_whole_report_is_shown_as_written(cx: &mut TestAppContext) {
    let (bench, cx) = opened(cx);
    let body = format!("{BODY}{}\n\nThe last line.", "wide".repeat(2000));
    act(&bench, cx, |dialog, _| {
        let load = dialog.review.load();
        assert_eq!(load, Call::Load(2));
        dialog.review.loaded(2, Ok(preview(PENDING, "", &body)));
    });
    let dialog = dialog(&bench, cx).unwrap();
    let (texts, wrapped, lines) = dialog.read_with(cx, |dialog, _| {
        let [title, body] = &dialog.written[..] else {
            panic!("a title and a body")
        };
        let rows = body.bounds().size.height / body.line_height();
        ([title.text(), body.text()], body.wrapped_text(), rows)
    });
    assert_eq!(texts, ["Reload leaves a closed tab on screen".into(), body]);
    assert!(wrapped.lines().all(|line| line.len() < 200));
    assert_eq!(lines.round() as usize, wrapped.split('\n').count());
    let within = cx.debug_bounds("bug-report-text").unwrap();
    let written = cx.debug_bounds("bug-report-body").unwrap();
    assert!(written.left() >= within.left() && written.right() <= within.right());
    assert!(written.bottom() > within.bottom());
    assert!(dialog.read_with(cx, |dialog, _| dialog.more_below()));
    press(cx, "end");
    bench.draw(cx);
    let written = cx.debug_bounds("bug-report-body").unwrap();
    assert!(written.bottom() <= within.bottom());
    assert!(!dialog.read_with(cx, |dialog, _| dialog.more_below()));
}

// Catches a duplicate issue.
#[gpui::test]
fn two_presses_send_one_confirmation(cx: &mut TestAppContext) {
    let (bench, cx) = opened(cx);
    let at = cx.debug_bounds("bug-report-create").unwrap().center();
    cx.simulate_click(at, Default::default());
    cx.simulate_click(at, Default::default());
    press(cx, "enter");
    press(cx, "escape");
    act(&bench, cx, |dialog, cx| dialog.create(cx));
    assert_eq!(calls(&bench, cx), [Call::Load(1), Call::Confirm]);
    act(&bench, cx, |dialog, _| {
        dialog.review.confirmed(Ok(report("Creating", "posting")));
    });
    bench.change(cx, |view| queue(&mut view.chrome, "created"));
    assert_eq!(calls(&bench, cx).last(), Some(&Call::Load(3)));
    act(&bench, cx, |dialog, cx| {
        dialog.create(cx);
        let created = preview("created", "Created GitHub issue #12.", BODY);
        dialog.review.loaded(3, Ok(created));
        dialog.create(cx);
    });
    assert_eq!(calls(&bench, cx).len(), 3);
    assert!(cx.debug_bounds("bug-report-create").is_none());
    click(cx, "bug-report-open");
    let url = "https://github.com/kieranajp/qrouton/issues/12";
    assert_eq!(cx.opened_url().as_deref(), Some(url));
    press(cx, "escape");
    bench.draw(cx);
    assert!(dialog(&bench, cx).is_none());
    assert!(cx.debug_bounds("review-bug-report").is_none());
}

// Catches a second issue for a report whose first may exist.
#[gpui::test]
fn a_lost_reply_never_offers_create_again(cx: &mut TestAppContext) {
    let (bench, cx) = opened(cx);
    // Asked for before Create, so its answer says nothing about what Create did.
    act(&bench, cx, |dialog, cx| {
        dialog.review.load();
        dialog.create(cx);
        let old = preview(PENDING, "", BODY);
        dialog.review.loaded(2, Ok(old.clone()));
        assert_eq!(dialog.review.step, Step::Sent);
        dialog.review.confirmed(Err("timed out".into()));
        dialog.review.loaded(2, Ok(old));
        dialog.create(cx);
    });
    assert_eq!(step(&bench, cx), Step::Unknown);
    assert_eq!(calls(&bench, cx), [Call::Load(1), Call::Confirm]);
    assert!(cx.debug_bounds("bug-report-create").is_none());
    let said = dialog(&bench, cx)
        .unwrap()
        .read_with(cx, |d, _| d.message());
    assert_eq!(said.as_deref(), Some("Check GitHub before trying again."));
    act(&bench, cx, |dialog, _| {
        let Call::Load(fresh) = dialog.review.load() else {
            panic!("a load")
        };
        dialog.review.loaded(fresh, Ok(preview(PENDING, "", BODY)));
        assert!(dialog.review.can_create());
    });
}

// Catches the outcome of an issue that was asked for going with the connection.
#[gpui::test]
fn a_connection_lost_after_create_says_to_check_github(cx: &mut TestAppContext) {
    for posting in [false, true] {
        let (bench, cx) = opened(cx);
        act(&bench, cx, |dialog, cx| {
            dialog.create(cx);
            if posting {
                let reply = Ok(report("Creating", "posting"));
                dialog.review.confirmed(reply);
            }
        });
        bench.change(cx, |view| view.status = State::Error("gone".into()));
        assert_eq!(step(&bench, cx), Step::Unknown);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let next = Rpc::unreachable(&runtime);
        bench.change(cx, |view| {
            view.status = State::Connected;
            view.rpc = Some(next);
        });
        assert_eq!(step(&bench, cx), Step::Unknown);
        assert!(matches!(calls(&bench, cx).last(), Some(Call::Load(_))));
        assert!(cx.debug_bounds("bug-report-create").is_none());
    }
}

// Catches a report cancelled by a network fault or by going to another session.
#[gpui::test]
fn a_lost_connection_leaves_the_report_pending(cx: &mut TestAppContext) {
    type Change = fn(&mut crate::session::View);
    let gone: Change = |view| view.status = State::Error("gone".into());
    let left: Change = |view| {
        view.chrome.slug = "second".into();
        view.chrome.bug_report_id.clear();
    };
    for change in [gone, left] {
        let (mut bench, cx) = opened(cx);
        let open = dialog(&bench, cx).unwrap();
        bench.change(cx, change);
        assert!(dialog(&bench, cx).is_none());
        open.read_with(cx, |open, _| assert_eq!(open.calls, [Call::Load(1)]));
        bench.change(cx, |view| {
            view.status = State::Connected;
            view.chrome.slug = "first".into();
            queue(&mut view.chrome, PENDING);
        });
        assert!(cx.debug_bounds("review-bug-report").is_some());
        assert_eq!(bench.typed(cx), ["agent x"]);
    }
}

// Catches a change of machine that cancels a report, or that leaves before an issue's outcome.
#[gpui::test]
fn changing_machine_waits_only_for_an_issue_being_created(cx: &mut TestAppContext) {
    let (bench, cx) = opened(cx);
    let change = |bench: &Bench, cx: &mut VisualTestContext| {
        bench.root.update_in(cx, |w, window, cx| {
            w.change_machine(Machine::away("forge"), false, window, cx);
            w.warning.clone()
        })
    };
    assert_eq!(change(&bench, cx), None);
    assert_eq!(calls(&bench, cx), [Call::Load(1)]);
    act(&bench, cx, |dialog, cx| dialog.create(cx));
    let wait = Some(strings::bug_report::WAIT.to_owned());
    assert_eq!(change(&bench, cx), wait);
}

// Catches a ticket or an agent's request for repositories opening over a report, or being lost
// behind it.
#[gpui::test]
fn a_ticket_or_a_repository_picker_waits_for_an_open_report(cx: &mut TestAppContext) {
    for ticket in [true, false] {
        let (bench, cx) = opened(cx);
        if ticket {
            bench.root.update(cx, |w, cx| {
                w.ticket = Some("https://linear.app/issue/PAY-212".into());
                w.offer_ticket(cx);
                w.new_session(String::new(), cx);
            });
        } else {
            bench.change(cx, |view| {
                view.chrome.picker = true;
                view.chrome.picker_id = "pick".into();
            });
        }
        assert!(!bench.root.read_with(cx, |w, _| w.assembly.visible()));
        press(cx, "escape");
        act(&bench, cx, |dialog, cx| {
            let cancelled = report("Cancelled", CANCELLED);
            if dialog.review.cancelled(Ok(cancelled)) {
                cx.emit(Closed { done: true });
            }
        });
        assert!(dialog(&bench, cx).is_none());
        assert!(cx.debug_bounds("review-bug-report").is_none());
        assert!(bench.root.read_with(cx, |w, _| w.assembly.visible()));
    }
}
