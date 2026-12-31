use super::age;
use crate::{artifacts::PullRef, commands::Intent, theme::*};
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
        Self::known(pr).unwrap_or(Self::Open)
    }
    pub(crate) fn known(pr: &Pull) -> Option<Self> {
        Some(match pr.state.as_str() {
            "open" => Self::Open,
            "draft" => Self::Draft,
            "merged" => Self::Merged,
            "closed" => Self::Closed,
            _ => return None,
        })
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

/// Opens the pull request's page, if it has one on GitHub.
pub(crate) fn pull_page(pr: &Pull) -> Option<Intent> {
    page(&pr.url)
}

fn page(url: &str) -> Option<Intent> {
    url.starts_with("https://github.com/")
        .then(|| Intent::PullRequest(url.to_owned()))
}

/// A pull request that a to-do names, with its state if GitHub has given one.
#[derive(Clone)]
pub struct Reference {
    pub(crate) pull: PullRef,
    pub(crate) state: Option<PullState>,
    /// The to-do is settled, so its reference is quiet whatever the state.
    pub(crate) settled: bool,
}

impl Reference {
    /// Everything the reference says, whether or not its colour can be seen.
    pub(crate) fn label(&self) -> String {
        let name = format!("{}#{}", self.pull.repo, self.pull.number);
        match self.state {
            Some(state) => format!("{name} · {}", state.look().2),
            None => name,
        }
    }
    pub(crate) fn page(&self) -> Option<Intent> {
        let PullRef { repo, number } = &self.pull;
        page(&format!("https://github.com/{repo}/pull/{number}"))
    }
    /// The short name in the colour of the state.
    pub(crate) fn caption(&self) -> Div {
        let name = self.pull.repo.rsplit('/').next().unwrap_or_default();
        let colour = match self.state {
            Some(state) if !self.settled => state.look().1,
            _ => QUIET,
        };
        LABEL
            .apply(mono(div()))
            .truncate()
            .text_color(rgb(colour))
            .child(format!("{name}#{}", self.pull.number))
    }
}

/// One pull request on one line. The Dashboard gives `light`, from 0 to 1, and its row has
/// a rule above it and is quieter once finished.
pub(crate) fn pull_row(pr: &Pull, width: f32, light: Option<f32>) -> Div {
    let room = width - if light.is_some() { 2. * PADDING } else { 0. };
    let wide = room > WIDE;
    let quiet = light.is_some() && !PullState::of(pr).live();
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
                d.child(slot().children(verdict.mark.map(|kind| mark(kind, verdict.colour))))
            } else {
                let number = pr.number;
                d.child(
                    small()
                        .debug_selector(move || format!("review-{number}"))
                        .flex_none()
                        .w(units(122.))
                        .truncate()
                        .text_color(rgb(verdict.colour))
                        .child(verdict.word),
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

    /// Catches an approval said of a finished pull request, or lost from an open one.
    #[test]
    fn only_a_live_pull_request_says_it_is_approved() {
        let mut pr = Pull {
            number: 7,
            title: "Fix totals".into(),
            review: "approved".into(),
            checks_failing: true,
            ..Default::default()
        };
        for (state, word) in [("merged", "Merged"), ("closed", "Closed")] {
            pr.state = state.into();
            assert_eq!(pull_label(&pr), format!("{word} #7 · Fix totals"));
            assert_eq!(verdict(&pr).word, word);
        }
        pr.state = "open".into();
        pr.checks_failing = false;
        assert_eq!(pull_label(&pr), "Open #7 · Fix totals · Approved");
    }
}
