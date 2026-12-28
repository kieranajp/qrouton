use super::age;
use crate::theme::*;
use gpui::{Div, FontWeight, SharedString, div, prelude::*, rgb};
use qrouton_rpc::v1::GitHubPullRequest as Pull;
use std::time::SystemTime;

/// The narrowest row that spells out its review and checks. Below it they are marks.
const WORDS: f32 = 500.;
/// Below this a row gives only the number, so that its title stays readable.
const REPOSITORY: f32 = 400.;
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

/// One pull request on one line. In a list it has a rule above it, and `light` from 0 to 1.
pub(crate) fn pull_row(pr: &Pull, width: f32, light: Option<f32>) -> Div {
    let verdict = verdict(pr);
    let checks = checks(pr);
    let words = width > WORDS;
    let updated = pr
        .updated_at
        .and_then(|at| SystemTime::try_from(at).ok())
        .and_then(|at| age(at, SystemTime::now()))
        .unwrap_or_default();
    let reference = row()
        .gap_0()
        .flex_none()
        .map(|d| match width {
            w if w <= REPOSITORY => d.min_w(units(40.)),
            w if words && w <= 580. => d.w(units(90.)),
            _ => d.w(units(132.)),
        })
        .when(width > REPOSITORY, |d| {
            d.child(
                small()
                    .min_w_0()
                    .truncate()
                    .child(pr.repo.rsplit('/').next().unwrap_or_default().to_owned()),
            )
        })
        .child(small().flex_none().child(format!("#{}", pr.number)));
    row()
        .size_full()
        .gap(units(12.))
        .when_some(light, |d, light| {
            d.px(units(14.))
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
                .text_color(rgb(STANDARD.label))
                .font_weight(FontWeight::MEDIUM)
                .child(pr.title.clone()),
        )
        .child(reference)
        .when(!words, |d| {
            d.child(
                row()
                    .flex_none()
                    .justify_end()
                    .gap(units(6.))
                    .w(units(2. * MARK + 6.))
                    .children(checks.map(|_| icon(Icon::Warning, DANGER_ON_KEY).size(units(MARK))))
                    .children(
                        verdict
                            .mark
                            .map(|mark| icon(mark, verdict.colour).size(units(MARK))),
                    ),
            )
        })
        .when(words, |d| {
            d.when(width > 580. || checks.is_some(), |d| {
                d.child(
                    small()
                        .flex_none()
                        .w(units(104.))
                        .text_color(rgb(DANGER_ON_KEY))
                        .children(checks),
                )
            })
            .child(
                small()
                    .flex_none()
                    .w(units(122.))
                    .truncate()
                    .text_color(rgb(verdict.colour))
                    .child(verdict.word),
            )
            .child(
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
}
