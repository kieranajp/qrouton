use super::age;
use crate::theme::*;
use gpui::{Div, FontWeight, SharedString, div, prelude::*, rgb};
use qrouton_rpc::v1::GitHubPullRequest as Pull;
use std::time::SystemTime;

// Room for the row’s content. A row with less gives up the repository and its age,
// then turns the words for its checks, and last its review, into marks.
const WIDE: f32 = 552.;
const CHECKS: f32 = 449.;
const REVIEW: f32 = 370.;
const PADDING: f32 = 14.;
const MARK: f32 = 15.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum PullState {
    Open,
    Draft,
    Merged,
    Closed,
}

impl PullState {
    pub(crate) fn of(pr: &Pull) -> Self {
        match pr.state.as_str() {
            "draft" => Self::Draft,
            "merged" => Self::Merged,
            "closed" => Self::Closed,
            _ => Self::Open,
        }
    }
    pub(crate) fn live(self) -> bool {
        matches!(self, Self::Open | Self::Draft)
    }
    /// The state’s icon, colour and word.
    pub(crate) fn look(self) -> (Icon, u32, &'static str) {
        match self {
            Self::Open => (Icon::PullOpen, GREEN, "Open"),
            Self::Draft => (Icon::PullDraft, DIM, "Draft"),
            Self::Merged => (Icon::PullMerged, SESSION_DOC, "Merged"),
            Self::Closed => (Icon::PullClosed, DIM, "Closed"),
        }
    }
    pub(crate) fn icon(self) -> gpui::Svg {
        let (kind, colour, _) = self.look();
        icon(kind, colour).size(units(MARK))
    }
}

struct Verdict {
    word: &'static str,
    colour: u32,
    /// Only for a verdict that the state’s own icon does not already show.
    mark: Option<Icon>,
}

fn verdict(pr: &Pull) -> Verdict {
    let state = PullState::of(pr);
    let (word, colour, mark) = match pr.review.as_str() {
        "changes-requested" if state.live() => ("Changes requested", GOLD, Some(Icon::Changes)),
        "approved" if state.live() => ("Approved", GREEN, Some(Icon::Done)),
        _ if state == PullState::Open => ("In review", QUIET, None),
        _ => {
            let (_, colour, word) = state.look();
            (word, colour, None)
        }
    };
    Verdict { word, colour, mark }
}

fn checks(pr: &Pull) -> Option<&'static str> {
    (pr.checks_failing && PullState::of(pr).live()).then_some("Checks failing")
}

/// Everything a pull request row says, whether or not it has room for the words.
pub(crate) fn pull_label(pr: &Pull) -> SharedString {
    let state = PullState::of(pr).look().2;
    let mut label = match pr.repo.as_str() {
        "" => format!("{state} #{} · {}", pr.number, pr.title),
        repo => format!("{state} {repo} #{} · {}", pr.number, pr.title),
    };
    let review = Some(verdict(pr).word).filter(|word| *word != state);
    for word in review.into_iter().chain(checks(pr)) {
        label.push_str(" · ");
        label.push_str(word);
    }
    label.into()
}

/// A pull request that is over, and was approved first.
fn landed(pr: &Pull) -> bool {
    !PullState::of(pr).live() && pr.review == "approved"
}

/// What the Dashboard’s row says, which adds the approval a finished one had.
pub(crate) fn listed_label(pr: &Pull) -> SharedString {
    match pull_label(pr) {
        label if landed(pr) => format!("{label} · Approved").into(),
        label => label,
    }
}

/// One pull request on one line. The Dashboard gives `light`, from 0 to 1, and its row has
/// a rule above it, is quieter once finished, and keeps the approval it had.
pub(crate) fn pull_row(pr: &Pull, width: f32, light: Option<f32>) -> Div {
    let room = width - if light.is_some() { 2. * PADDING } else { 0. };
    let wide = room > WIDE;
    let quiet = light.is_some() && !PullState::of(pr).live();
    let landed = light.is_some() && landed(pr);
    let verdict = verdict(pr);
    let checks = checks(pr);
    let mark = |kind, colour| icon(kind, colour).size(units(MARK));
    let slot = || row().flex_none().justify_end().w(units(MARK));
    let updated = pr
        .updated_at
        .and_then(|at| SystemTime::try_from(at).ok())
        .and_then(|at| age(at, SystemTime::now()))
        .unwrap_or_default();
    let reference = if wide {
        let repo = pr.repo.rsplit('/').next().unwrap_or_default().to_owned();
        row()
            .gap_0()
            .w(units(132.))
            .child(small().min_w_0().truncate().child(repo))
    } else {
        row().min_w(units(40.))
    };
    row()
        .size_full()
        .gap(units(12.))
        .when_some(light, |d, light| {
            d.px(units(PADDING))
                .border_t_1()
                .border_color(gpui::white().opacity(0.06))
                .bg(gpui::white().opacity(0.13 * light))
        })
        .child(PullState::of(pr).icon())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_color(rgb(if quiet { QUIET } else { STANDARD.label }))
                .when(!quiet, |d| d.font_weight(FontWeight::MEDIUM))
                .child(pr.title.clone()),
        )
        .child(
            reference
                .flex_none()
                .child(small().flex_none().child(format!("#{}", pr.number))),
        )
        .map(|d| {
            if room < CHECKS {
                d.child(slot().children(checks.map(|_| mark(Icon::Warning, DANGER_ON_KEY))))
            } else {
                d.child(
                    small()
                        .flex_none()
                        .w(units(104.))
                        .text_color(rgb(DANGER_ON_KEY))
                        .children(checks),
                )
            }
        })
        .map(|d| {
            if room < REVIEW {
                let sign = verdict.mark.map(|kind| (kind, verdict.colour));
                let sign = sign.or(landed.then_some((Icon::Done, GREEN)));
                d.child(slot().children(sign.map(|(kind, colour)| mark(kind, colour))))
            } else {
                let selector =
                    format!("{}-{}", if landed { "landed" } else { "review" }, pr.number);
                d.child(
                    small()
                        .debug_selector(move || selector)
                        .flex_none()
                        .w(units(122.))
                        .truncate()
                        .text_color(rgb(verdict.colour))
                        .child(if landed {
                            format!("{} · Approved", verdict.word)
                        } else {
                            verdict.word.into()
                        }),
                )
            }
        })
        .when(wide, |d| {
            d.child(
                small()
                    .flex_none()
                    .w(units(30.))
                    .text_right()
                    .child(updated),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pull_request_state_has_its_own_icon_and_word() {
        let looks = ["open", "draft", "merged", "closed"].map(|state| {
            let pr = Pull {
                state: state.into(),
                ..Default::default()
            };
            let (kind, _, word) = PullState::of(&pr).look();
            assert_eq!(word.to_lowercase(), state);
            (kind, word)
        });
        for (i, (kind, word)) in looks.iter().enumerate() {
            for (other, twin) in &looks[..i] {
                assert!(kind != other && word != twin, "{word} looks like {twin}");
            }
        }
    }

    #[test]
    fn a_pull_request_label_keeps_the_words_a_narrow_row_drops() {
        let mut pr = Pull {
            repo: "harbour/web".into(),
            number: 7,
            title: "Fix totals".into(),
            state: "draft".into(),
            review: "changes-requested".into(),
            checks_failing: true,
            ..Default::default()
        };
        assert_eq!(
            pull_label(&pr),
            "Draft harbour/web #7 · Fix totals · Changes requested · Checks failing"
        );
        pr.state = "merged".into();
        assert_eq!(pull_label(&pr), "Merged harbour/web #7 · Fix totals");
    }

    /// Catches the Dashboard dropping the approval, or Overview gaining it.
    #[test]
    fn only_the_dashboard_says_a_finished_pull_request_was_approved() {
        let mut pr = Pull {
            number: 7,
            title: "Fix totals".into(),
            review: "approved".into(),
            checks_failing: true,
            ..Default::default()
        };
        for (state, word) in [("merged", "Merged"), ("closed", "Closed")] {
            pr.state = state.into();
            let label = format!("{word} #7 · Fix totals");
            assert_eq!(pull_label(&pr), label);
            assert_eq!(listed_label(&pr), format!("{label} · Approved"));
        }
        pr.state = "open".into();
        assert_eq!(listed_label(&pr), pull_label(&pr));
    }
}
