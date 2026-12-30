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

/// How tall ssh's words may be before they scroll.
const WORDS: f32 = 220.;

/// Text that a machine wrote or will read. With a name for its place, it scrolls when
/// it is long, by pointer or by keyboard.
pub(crate) fn well(text: impl Into<gpui::SharedString>, scrolls: Option<&'static str>) -> Div {
    column().flex_none().child(Well {
        text: text.into(),
        scrolls,
    })
}

#[derive(IntoElement)]
struct Well {
    text: gpui::SharedString,
    scrolls: Option<&'static str>,
}

struct Scrolling {
    text: gpui::SharedString,
    focus: FocusHandle,
    scroll: gpui::ScrollHandle,
}

impl Scrolling {
    fn long(&self) -> bool {
        self.scroll.max_offset().y > px(0.)
    }

    fn key(&self, event: &gpui::KeyDownEvent, window: &mut Window, cx: &mut App) {
        let line = pixels(window, LINE);
        let page = self.scroll.bounds().size.height * 0.85;
        let most = self.scroll.max_offset().y;
        let down = match event.keystroke.key.as_str() {
            _ if event.keystroke.modifiers.modified() => return,
            "up" => -line,
            "down" => line,
            "pageup" => -page,
            "pagedown" => page,
            "home" => -most,
            "end" => most,
            _ => return,
        };
        let mut at = self.scroll.offset();
        at.y = (at.y - down).clamp(-most, px(0.));
        self.scroll.set_offset(at);
        window.refresh();
        window.prevent_default();
        cx.stop_propagation();
    }
}

/// How tall a line of ssh's words is.
const LINE: f32 = 18.;

impl RenderOnce for Well {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let shade = gpui::BoxShadow::new(px(0.), px(2.), rgb(WELL_SHADE).into()).inset();
        let text = self.text.clone();
        let body = Metrics(11.5, LINE)
            .apply(mono(div()))
            .id(self.scrolls.unwrap_or("ssh-words"))
            .debug_selector(|| "ssh-words".to_owned())
            .role(Role::Label)
            .aria_label(self.text.clone())
            .px(units(13.))
            .pt(units(10.))
            .pb(units(11.))
            .rounded(units(2.))
            .bg(rgb(WELL))
            .shadow(vec![shade])
            .text_color(rgb(TEXT))
            .child(
                div()
                    .debug_selector(|| "ssh-text".to_owned())
                    .child(self.text),
            );
        let well = column().relative();
        let Some(name) = self.scrolls else {
            return well.child(body);
        };
        let state = window.use_keyed_state((name, 0usize), cx, |_, cx| Scrolling {
            text: text.clone(),
            focus: cx.focus_handle().tab_stop(true),
            scroll: Default::default(),
        });
        if state.read(cx).text != text {
            // New words are read from the top.
            state.update(cx, |state, _| {
                state.text = text;
                state.scroll.set_offset(Default::default());
            });
        }
        let now = state.read(cx);
        let long = now.long();
        let ringed = long && now.focus.is_focused(window) && window.last_input_was_keyboard();
        let body = body
            .max_h(units(WORDS))
            .overflow_y_scroll()
            .track_scroll(&now.scroll)
            .when(long, |d| {
                let state = state.clone();
                d.track_focus(&now.focus)
                    .on_key_down(move |event, window, cx| {
                        state.update(cx, |state, cx| state.key(event, window, cx))
                    })
            });
        // Its length is known only once it has been laid out.
        let measure = gpui::canvas(
            move |_, window, cx| {
                if state.read(cx).long() != long {
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
            |_, _, _, _| (),
        );
        well.child(body)
            .child(measure.absolute().size_0())
            .when(ringed, |d| d.child(ui::ring()))
    }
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
    scrolls: Option<&'static str>,
    copy: impl FnOnce() -> Action,
) -> Div {
    use strings::machines::*;
    let body = column().flex_none().gap(units(9.));
    let words = (!down.text.is_empty() && !down.own)
        .then(|| well(down.text.trim_end().to_owned(), scrolls));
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
            .child(well(builds(host, &down.build, DESKTOP.build), scrolls)),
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
