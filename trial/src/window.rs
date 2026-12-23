use gpui::{Context, Div, Role, Stateful, Window, div, prelude::*, px, rgb};
use qrouton_gpui::{
    session::{Choice, State, View},
    strings,
};
use tokio::sync::watch;

pub struct Workbench {
    view: View,
    commands: watch::Sender<Choice>,
}

impl Workbench {
    pub fn new(
        commands: watch::Sender<Choice>,
        mut updates: watch::Receiver<View>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn(async move |this, cx| {
            while updates.changed().await.is_ok() {
                let next = updates.borrow_and_update().clone();
                if this
                    .update(cx, |this, cx| {
                        if this.view.accept(next) {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            view: View::default(),
            commands,
        }
    }

    fn choose(&mut self, slug: Option<String>, cx: &mut Context<Self>) {
        self.commands
            .send_replace(Choice::next(&mut self.view, slug));
        cx.notify();
    }
}

fn button(label: &'static str) -> Stateful<Div> {
    div()
        .id(label)
        .role(Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .rounded_md()
        .px_3()
        .py_1()
        .bg(rgb(0x303743))
        .hover(|el| el.bg(rgb(0x455063)))
        .child(label)
}

impl Render for Workbench {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let view = &self.view;
        let chrome = &view.chrome;
        let mut detail = div().flex_1().min_w_0().flex().flex_col().p_6().gap_4();
        let (status, color) = match &view.status {
            State::Connecting => (strings::CONNECTING, 0xf3c878),
            State::Loading => (strings::OPENING, 0xf3c878),
            State::Connected => (strings::CONNECTED, 0x79dcb7),
            State::Error(message) => {
                detail = detail.child(message.clone()).child(
                    div().flex().child(
                        button(strings::RETRY)
                            .on_click(cx.listener(|this, _, _, cx| this.choose(None, cx))),
                    ),
                );
                (strings::OFFLINE, 0xff988b)
            }
        };
        let online = matches!(view.status, State::Connected | State::Loading);
        let mut rail = div()
            .id("sessions")
            .w(px(250.))
            .h_full()
            .bg(rgb(0x1d2129))
            .flex()
            .flex_col()
            .p_3()
            .gap_2()
            .overflow_y_scroll()
            .child(
                div()
                    .px_3()
                    .py_2()
                    .text_color(rgb(0xabb7c8))
                    .child(strings::SESSIONS),
            );
        if online {
            for row in &chrome.sessions {
                let slug = row.slug.clone();
                let selected = slug == chrome.slug;
                let label = if row.name.is_empty() {
                    slug.clone()
                } else {
                    row.name.clone()
                };
                rail = rail.child(
                    div()
                        .id(slug.clone())
                        .role(Role::Button)
                        .aria_label(label.clone())
                        .aria_selected(selected)
                        .rounded_md()
                        .px_3()
                        .py_2()
                        .cursor_pointer()
                        .truncate()
                        .flex_none()
                        .when(selected, |row| {
                            row.bg(rgb(0x28483f)).text_color(rgb(0x96edcc))
                        })
                        .hover(|row| row.bg(rgb(0x344354)))
                        .child(label)
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.choose(Some(slug.clone()), cx)),
                        ),
                );
            }
            if chrome.slug.is_empty() {
                detail = detail
                    .child(div().text_xl().child(strings::DASHBOARD))
                    .child(if chrome.sessions.is_empty() {
                        strings::EMPTY
                    } else {
                        strings::PICK
                    });
            } else {
                detail = detail
                    .child(div().text_xl().child(chrome.slug.clone()))
                    .child(div().flex().flex_wrap().gap_2().children(
                        view.surfaces.tabs.iter().map(|tab| {
                            div()
                                .px_3()
                                .py_1()
                                .border_b_2()
                                .border_color(rgb(
                                    if Some(tab.id.as_str()) == view.selected_tab() {
                                        0x79dcb7
                                    } else {
                                        0x303743
                                    },
                                ))
                                .child(tab.label.clone())
                        }),
                    ));
            }
        }
        let bar = div()
            .flex()
            .items_center()
            .justify_between()
            .px_5()
            .py_3()
            .bg(rgb(0x242a34))
            .child(strings::TITLE)
            .child(
                div()
                    .flex()
                    .gap_4()
                    .items_center()
                    .child(div().text_color(rgb(color)).child(status))
                    .child(button(strings::QUIT).on_click(|_, _, cx| cx.quit())),
            );
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x15181e))
            .text_color(rgb(0xe4ebf3))
            .child(bar)
            .child(div().flex().flex_1().min_h_0().child(rail).child(detail))
    }
}
