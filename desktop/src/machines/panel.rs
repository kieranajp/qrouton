use crate::{
    link::{Down, Question, Reason, Secret},
    session::DESKTOP,
    strings,
    text_input::Input,
    theme::*,
    ui::{self, Action, Button, Control},
};
use gpui::{App, Div, Entity, FocusHandle, Role, Stateful, Window, div, prelude::*, px, rgb};

/// What the keys in a question or a failure do.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Press {
    Answer,
    Trust,
    Cancel,
    Again,
    Close,
}

/// Where the user answers one question. The field goes with it.
pub(crate) struct Prompt {
    question: Question,
    field: Entity<Input>,
    /// Has the keyboard first when ssh asks for trust, so that Enter cannot give it.
    safe: FocusHandle,
}

impl Prompt {
    /// Takes away the prompt for a question that is no longer asked.
    pub fn expire(slot: &mut Option<Self>, asked: Option<&Question>, cx: &mut App) {
        if let Some(old) = slot.take_if(|prompt| Some(&prompt.question) != asked) {
            old.take(cx);
        }
    }

    /// Keeps the prompt for the question that is on screen, and no other. A new one
    /// has the keyboard, unless something above it does.
    pub fn sync(
        slot: &mut Option<Self>,
        asked: Option<&Question>,
        top: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        Self::expire(slot, asked, cx);
        if slot.is_some() {
            return;
        }
        if let Some(question) = asked {
            let prompt = Self {
                question: question.clone(),
                field: cx.new(|cx| Input::secret(strings::machines::ANSWER, cx)),
                safe: cx.focus_handle().tab_stop(true),
            };
            if !top {
                // It stays with whatever covers this.
            } else if question.trust() {
                prompt.safe.focus(window, cx);
            } else {
                prompt.field.read(cx).focus.clone().focus(window, cx);
            }
            *slot = Some(prompt);
        }
    }

    pub fn id(&self) -> u64 {
        self.question.id
    }

    pub fn typing(&self, window: &Window, cx: &App) -> bool {
        self.field.read(cx).focus.is_focused(window)
    }

    /// Empties the field.
    pub fn take(&self, cx: &mut App) -> Secret {
        self.field.update(cx, |field, cx| field.take(cx))
    }
}

/// What ssh takes for trusting an unknown host.
pub(crate) fn yes() -> Secret {
    Secret::new("yes".into())
}

pub(crate) fn headline(host: Option<&str>, down: &Down) -> String {
    use strings::machines::*;
    let Some(host) = host else {
        return NO_WINDOW.into();
    };
    match down.reason {
        Reason::Lost => lost(host),
        Reason::Unreachable => unreachable(host),
        Reason::Refused => refused(host),
        Reason::HostKey => host_key(host),
        Reason::NoDaemon => not_running(host),
        Reason::NotFound => not_found(host),
        Reason::Version => version(host),
        Reason::Window => no_window(host),
        Reason::Other => not_connected(host),
    }
}

/// Words that assistive technology reads out too.
pub(crate) fn told(
    id: impl Into<gpui::ElementId>,
    text: impl Into<gpui::SharedString>,
) -> Stateful<Div> {
    let text = text.into();
    div()
        .id(id)
        .role(Role::Label)
        .aria_label(text.clone())
        .child(text)
}

/// Text that a machine wrote or will read. Beyond any limit to its height it scrolls.
pub(crate) fn well(text: impl Into<gpui::SharedString>, limit: Option<f32>) -> Div {
    let text = text.into();
    let shade = gpui::BoxShadow::new(px(0.), px(2.), rgb(WELL_SHADE).into()).inset();
    column().flex_none().child(
        Metrics(11.5, 18.)
            .apply(mono(div()))
            .id("ssh-words")
            .debug_selector(|| "ssh-words".to_owned())
            .role(Role::Label)
            .aria_label(text.clone())
            .when_some(limit, |d, limit| d.max_h(units(limit)).overflow_y_scroll())
            .px(units(13.))
            .pt(units(10.))
            .pb(units(11.))
            .rounded(units(2.))
            .bg(rgb(WELL))
            .shadow(vec![shade])
            .text_color(rgb(TEXT))
            .child(text),
    )
}

pub(crate) fn busy() -> impl IntoElement {
    row()
        .id("machine-busy")
        .role(Role::Status)
        .aria_label(strings::CONNECTING)
        .flex_none()
        .gap(units(8.))
        .text_color(rgb(DIM))
        .child(ui::working("connecting"))
        .child(strings::CONNECTING)
}

pub(crate) fn question(
    host: &str,
    question: &Question,
    prompt: &Prompt,
    mut bind: impl FnMut(Control, Press) -> Action,
) -> Div {
    use strings::machines::*;
    let cancel = |strength| Control::button("cancel-answer", strings::CANCEL, strength);
    if question.trust() {
        return column()
            .flex_none()
            .child(told("first-time", first_time(host)).mb(units(9.)))
            .child(well(question.text.trim_end().to_owned(), None))
            .child(
                keys()
                    .child(bind(
                        Control::button("trust", trust(host), Button::Neutral),
                        Press::Trust,
                    ))
                    .child(bind(
                        cancel(Button::Lifted).track(&prompt.safe),
                        Press::Cancel,
                    )),
            );
    }
    column()
        .flex_none()
        .child(
            LABEL
                .apply(mono(div()))
                .id("ssh-question")
                .role(Role::Label)
                .aria_label(question.text.clone())
                .mb(units(8.))
                .text_color(rgb(TEXT))
                .child(question.text.trim_end().to_owned()),
        )
        .child(
            row()
                .flex_wrap()
                .gap(units(9.))
                .child(
                    div()
                        .flex_1()
                        .min_w(units(150.))
                        .child(prompt.field.clone()),
                )
                .child(bind(
                    Control::button("answer", CONTINUE, Button::Primary),
                    Press::Answer,
                ))
                .child(bind(cancel(Button::Neutral), Press::Cancel)),
        )
        .child(small().mt(units(10.)).child(told("not-kept", NOT_KEPT)))
}

/// What is known of a failure, under its headline.
pub(crate) fn said(
    host: Option<&str>,
    down: &Down,
    limit: Option<f32>,
    copy: impl FnOnce() -> Action,
) -> Div {
    use strings::machines::*;
    let body = column().flex_none().gap(units(9.));
    let words =
        (!down.text.is_empty() && !down.own).then(|| well(down.text.trim_end().to_owned(), limit));
    match (down.reason, host) {
        (Reason::NoDaemon, _) => body
            .children(words)
            .child(small().child(told("run-there", RUN_THERE)))
            .child(
                row()
                    .gap(units(9.))
                    .child(
                        LABEL
                            .apply(mono(row()))
                            .flex_1()
                            .min_w_0()
                            .h(units(30.))
                            .px(units(11.))
                            .rounded(units(2.))
                            .bg(rgb(WELL))
                            .text_color(rgb(TEXT))
                            .child(told("possess", POSSESS)),
                    )
                    .child(copy()),
            ),
        (Reason::Version, Some(host)) if !down.build.is_empty() => body
            .child(
                if [down.build.as_str(), DESKTOP.build]
                    .iter()
                    .all(|b| numbered(b))
                {
                    UPGRADE_LOWER
                } else {
                    UPGRADE_OLDER
                },
            )
            .child(well(builds(host, &down.build, DESKTOP.build), limit)),
        _ if down.own && !down.text.is_empty() => {
            body.child(told("own-words", down.text.clone()).text_color(rgb(ON_KEY)))
        }
        _ => body.children(words),
    }
}

fn numbered(build: &str) -> bool {
    build.starts_with(|c: char| c.is_ascii_digit()) && build.contains('.')
}

pub(crate) fn failure(
    host: Option<&str>,
    down: &Down,
    copy: impl FnOnce() -> Action,
    mut bind: impl FnMut(Control, Press) -> Action,
) -> Div {
    let headline = headline(host, down);
    column()
        .flex_none()
        .child(
            div()
                .id("machine-failure")
                .role(Role::Alert)
                .aria_label(headline.clone())
                .mb(units(9.))
                .text_color(rgb(DANGER_ON_KEY))
                .child(headline),
        )
        .child(said(host, down, None, copy))
        .child(
            keys()
                .child(bind(
                    Control::button("try-again", strings::TRY_AGAIN, Button::Neutral),
                    Press::Again,
                ))
                .child(bind(
                    Control::button("close-failure", strings::CLOSE, Button::Neutral),
                    Press::Close,
                )),
        )
}

fn keys() -> Div {
    row().flex_wrap().mt(units(13.)).gap(units(9.))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Catches a trust key offered for anything but an unknown host, such as a key
    // that has changed or a password that mentions one.
    #[test]
    fn only_a_yes_or_no_question_asks_for_trust() {
        for (text, trust) in [
            (
                "Are you sure you want to continue connecting (yes/no/[fingerprint])? ",
                true,
            ),
            (
                "Are you sure you want to continue connecting (yes/no)? ",
                true,
            ),
            ("me@forge's password: ", false),
            ("WARNING: REMOTE HOST IDENTIFICATION HAS CHANGED!", false),
        ] {
            let text = text.to_owned();
            assert_eq!(Question { id: 1, text }.trust(), trust);
        }
    }

    // Catches a failure under another one's headline.
    #[test]
    fn every_reason_has_its_own_headline() {
        use Reason::*;
        let all = [
            Lost,
            Unreachable,
            Refused,
            HostKey,
            NoDaemon,
            NotFound,
            Version,
            Window,
            Other,
        ];
        let titles: std::collections::HashSet<_> = all
            .into_iter()
            .map(|reason| headline(Some("forge"), &Down::said(reason, String::new())))
            .collect();
        assert_eq!(titles.len(), all.len());
        assert!(titles.iter().all(|title| title.contains("forge")));
    }
}
