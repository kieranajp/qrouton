use super::*;
use crate::commands::browse;
#[derive(PartialEq, Debug)]
enum State {
    Ready,
    Absent,
    Stopped,
    Missing,
    Pulling,
    Failed,
    Unknown,
}
impl State {
    fn from(status: &v1::OllamaStatus) -> Self {
        match status.state.as_str() {
            "ready" => Self::Ready,
            "unreachable" if status.installed => Self::Stopped,
            "unreachable" => Self::Absent,
            "missing" => Self::Missing,
            "pulling" => Self::Pulling,
            "failed" => Self::Failed,
            _ => Self::Unknown,
        }
    }
}
fn progress(status: &v1::OllamaStatus) -> Option<f32> {
    (status.total > 0).then(|| status.completed.clamp(0, status.total) as f32 / status.total as f32)
}
#[derive(Default)]
pub(super) struct Download {
    started: bool,
}
impl Download {
    // A pull starts with an ordered event. Its failure can precede the check reply.
    pub(super) fn accept(&mut self, state: &str) -> bool {
        match state {
            "pulling" => {
                self.started = true;
                false
            }
            "failed" => std::mem::take(&mut self.started),
            _ => false,
        }
    }
}
impl Settings {
    pub(super) fn set_model(&mut self, status: Option<v1::OllamaStatus>) {
        let scroll = self.scroll();
        if scroll.max_offset().y > px(0.) && scroll.offset().y + scroll.max_offset().y <= px(1.) {
            scroll.scroll_to_bottom()
        }
        self.search = status;
    }
    pub(crate) fn download_event(
        &mut self,
        rpc: &Rpc,
        status: v1::OllamaStatus,
        cx: &mut Context<Self>,
    ) {
        if self.page == Page::Folders
            && self.rpc.same_connection(rpc)
            && self.rpc.active()
            && self.download.accept(&status.state)
        {
            self.next_probe();
            self.set_model(Some(status));
            self.search_error = None;
            cx.notify()
        }
    }
    pub(super) fn model(&self, cx: &mut Context<Self>) -> Div {
        let block = group(SEARCH_LABEL)
            .mt(units(12.))
            .child(div().text_color(rgb(DIM)).mb(units(14.)).child(SEARCH_HINT));
        let action = |operation, label| {
            let key = Control::button(
                "search-model",
                label,
                if operation == "cancel" {
                    Button::Neutral
                } else {
                    Button::Primary
                },
            );
            if self.rpc.active() {
                key.on_activate(cx.listener(move |this, _, _, cx| this.search(operation, cx)))
                    .reveal(self.scroll())
            } else {
                key.disabled()
            }
        };
        if let Some(error) = &self.search_error {
            return block.child(
                self.flow()
                    .child(warning(error.clone()))
                    .child(action("check", strings::CHECK_AGAIN)),
            );
        }
        let Some(status) = &self.search else {
            return block.child(secondary().child(CHECKING));
        };
        use self::State::*;
        let state = State::from(status);
        let (title, hint, cmd, key) = match state {
            Ready => (READY, READY_HINT, None, None),
            Absent => (
                ABSENT,
                ABSENT_HINT,
                Some(ollama_install(self.here())),
                Some(action("check", strings::CHECK_AGAIN)),
            ),
            Stopped => (
                STOPPED,
                STOPPED_HINT,
                Some("ollama serve"),
                Some(action("check", strings::CHECK_AGAIN)),
            ),
            Missing => (
                MISSING_MODEL,
                MISSING_HINT,
                None,
                Some(action("pull", DOWNLOAD)),
            ),
            Pulling => (
                PULLING,
                PULL_HINT,
                None,
                Some(action("cancel", strings::CANCEL)),
            ),
            Failed => (
                FAILED,
                &*status.reason,
                None,
                Some(action("pull", TRY_AGAIN)),
            ),
            Unknown => (
                strings::UNAVAILABLE,
                &*status.detail,
                None,
                Some(action("check", strings::CHECK_AGAIN)),
            ),
        };
        let (symbol, color) = match state {
            Ready => (Icon::Done, DIM),
            Pulling => (Icon::Next, DIM),
            Failed => (Icon::Failed, RED),
            _ => (Icon::Warning, GOLD),
        };
        let mut info = column()
            .when(!self.stacked, |d| d.flex_1())
            .child(title)
            .child(if state == Failed {
                code(hint.to_owned())
            } else {
                let hint = hint.to_owned();
                small().child(if matches!(state, Absent | Stopped) {
                    strings::repair(hint, &self.rpc.machine)
                } else {
                    hint
                })
            });
        if let Some(cmd) = cmd {
            info = info.child(
                div()
                    .mt(units(8.))
                    .child(self.snippet("ollama-help", cmd, cx)),
            )
        }
        if state == Absent {
            let page = Control::feature("ollama-page", OLLAMA_PAGE)
                .content(|d| {
                    d.h_auto()
                        .px_0()
                        .child(small().text_color(rgb(ACCENT_TEXT)).child(OLLAMA_PAGE))
                })
                .on_activate(|_, _, cx| browse(&format!("https://{OLLAMA_PAGE}"), cx))
                .reveal(self.scroll());
            info = info.child(
                row()
                    .flex_wrap()
                    .gap(units(4.))
                    .mt(units(8.))
                    .child(small().child(OR_DOWNLOAD))
                    .child(page),
            )
        }
        if state == Pulling {
            if let Some(ratio) = progress(status) {
                info = info.child(
                    row()
                        .mt(units(8.))
                        .child(
                            div()
                                .flex_1()
                                .h(units(12.))
                                .bg(rgb(WELL_DEEP))
                                .child(div().h_full().bg(rgb(BLUE)).w(gpui::relative(ratio))),
                        )
                        .child(code(bytes(status.completed, status.total))),
                )
            } else {
                info = info.child(code(status.detail.clone()))
            }
        }
        let line = self
            .flow()
            .items_start()
            .when(self.stacked, |d| d.items_stretch())
            .child(info)
            .when(matches!(state, Ready | Missing), |d| {
                d.child(code(status.model.clone()))
            })
            .children(key);
        block.child(
            divider(row())
                .pt(units(15.))
                .items_start()
                .gap(units(14.))
                .child(icon(symbol, color))
                .child(column().flex_1().child(line)),
        )
    }
}

#[test]
fn queued_failure_before_retry_starts_cannot_hide_a_new_download() {
    let mut download = Download::default();
    assert!(!download.accept("failed"));
    assert!(!download.accept("pulling"));
    assert!(download.accept("failed"));
    assert!(!download.accept("failed"));
}

#[test]
fn unreachable_distinguishes_stopped_from_absent_and_unknown_totals_have_no_progress_bar() {
    use self::State::*;
    for (state, installed, expected) in [
        ("ready", true, Ready),
        ("unreachable", false, Absent),
        ("unreachable", true, Stopped),
        ("pulling", true, Pulling),
        ("missing", true, Missing),
        ("failed", true, Failed),
    ] {
        assert_eq!(
            State::from(&v1::OllamaStatus {
                state: state.into(),
                installed,
                ..Default::default()
            }),
            expected
        )
    }
    let mut status = v1::OllamaStatus {
        completed: 2,
        ..Default::default()
    };
    assert_eq!(progress(&status), None);
    status.total = 8;
    assert_eq!(progress(&status), Some(0.25));
}
