use gpui::{
    App, AppContext, Bounds, Context, FocusHandle, KeyDownEvent, Role, Window, WindowBounds,
    WindowOptions, div, prelude::*, px, size,
};
use qrouton_window::ui::{
    self, ActionIcon, Button, Control, KeySize, MenuItem, OptionRow, SessionContent, Tab, TabIcon,
};

use qrouton_rpc::v1::{AgentSummary, SessionRepo, SessionRow, Sticker, TodoRollup};

const DUPLICATES: [&str; 2] = ["harbour-1", "harbour-2"];
const PROJECT: &str = "Prevent duplicate refunds in Harbour";
struct Gallery {
    focus: FocusHandle,
    fields: [[gpui::Entity<ui::Input>; 3]; 2],
    count: usize,
    last: &'static str,
    feedback: Option<(&'static str, gpui::Task<()>)>,
    expanded: bool,
    moved: [bool; 2],
    plain: bool,
    tab: usize,
    option: usize,
}

impl Gallery {
    fn record(&mut self, label: &'static str, cx: &mut Context<Self>) {
        self.last = label;
        self.count += 1;
        cx.notify();
    }
    fn key(&mut self, e: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match e.keystroke.key.as_str() {
            "tab" if e.keystroke.modifiers.shift => window.focus_prev(cx),
            "tab" => window.focus_next(cx),
            "up" | "down" => {
                self.focus.focus(window, cx);
                self.option = 1 - self.option;
                cx.notify();
            }
            "enter" if self.focus.is_focused(window) => self.record(DUPLICATES[self.option], cx),
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }
}
impl Render for Gallery {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let activate = |item: Control, name: &'static str| {
            item.on_activate(cx.listener(move |this, _, _, cx| this.record(name, cx)))
        };
        let row = || div().flex().flex_none().items_center().flex_wrap().gap_2();
        let mut buttons = row()
            .items_start()
            .child(activate(
                Control::button("switch", "Switch session", Button::Primary).size(KeySize::Large),
                "Switch session",
            ))
            .child(activate(
                Control::button("expand", "Expand all", Button::Neutral),
                "Expand all",
            ));
        for (label, message, size) in [
            ("Copy", "Copied", KeySize::Small),
            ("Reload", "Reloading…", KeySize::Standard),
        ] {
            let active = self.feedback.as_ref().is_some_and(|(key, _)| *key == label);
            let key = Control::feedback(label, label, message, active).size(size);
            buttons = buttons.child(if active && label == "Reload" {
                key.busy()
            } else {
                key.on_activate(cx.listener(move |this, _, _, cx| {
                    this.record(label, cx);
                    this.feedback = Some((
                        label,
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(ui::FEEDBACK_DURATION).await;
                            let _ = this.update(cx, |this, cx| {
                                this.feedback = None;
                                cx.notify();
                            });
                        }),
                    ));
                }))
            });
        }
        let dialog = ui::confirmation(
            ui::Prompt::stop("Shell"),
            None,
            |key| {
                key.on_activate(cx.listener(|this, event, _, cx| {
                    this.record(
                        if ui::safe_enter(event) {
                            "Keep open"
                        } else {
                            "Stop and close"
                        },
                        cx,
                    )
                }))
            },
            |key| activate(key, "Keep open"),
            1.,
        );
        let mut icons = row();
        for (label, icon) in [
            ("Dashboard", ActionIcon::Dashboard),
            ("Add", ActionIcon::Add),
            ("Settings", ActionIcon::Settings),
            ("New shell", ActionIcon::NewShell),
            ("App menu", ActionIcon::Menu),
            ("Close tab", ActionIcon::CloseTab { selected: false }),
            ("Copy path", ActionIcon::Copy(false)),
            ("Find", ActionIcon::Find),
            ("Switch session", ActionIcon::Switch),
            ("Previous match", ActionIcon::Previous),
            ("Next match", ActionIcon::Next),
            ("Close Find", ActionIcon::CloseFind),
        ] {
            icons = icons.child(activate(
                Control::icon(format!("icon-{label}"), label, icon, None),
                label,
            ));
        }
        let mut tabs = row().id("tabs").role(Role::TabList);
        for (index, (name, icon)) in [
            ("Overview", TabIcon::Tree),
            ("Plan", TabIcon::Badge("P2".into())),
            ("Unit tests", TabIcon::Failed(Some(1))),
            ("Shell", TabIcon::Shell),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = index == self.tab;
            let tab = Control::tab(
                name,
                Tab {
                    name: name.into(),
                    caption: name.into(),
                    selected,
                    terminal: matches!(icon, TabIcon::Shell | TabIcon::Failed(_)),
                    held: index == 1,
                    icon,
                },
            )
            .on_activate(cx.listener(move |this, _, _, cx| {
                this.tab = index;
                this.record(name, cx);
            }));
            let close = (index != 0).then(|| {
                activate(
                    Control::icon(
                        ("close", index),
                        "Close tab",
                        ActionIcon::CloseTab { selected },
                        None,
                    ),
                    "Close tab",
                )
            });
            let idle = tab.idle_tab();
            tabs = tabs.child(ui::FadingTab::new(
                ui::tab_group(("sample", index), tab, close),
                idle,
            ));
        }
        tabs = tabs.child(activate(Control::tab_menu(7, false), "More tabs"));
        let mut rail = row();
        for (index, (name, repo, state, symbol, colour, docs, todos)) in [
            (PROJECT, "payments-api", "working", "star", "blue", 3, 1),
            (
                "Invoice PDF layout",
                "merchant-web",
                "needs_you",
                "question",
                "orange",
                2,
                0,
            ),
            (
                "Settle ledger rounding",
                "ledger",
                "unread",
                "bookmark",
                "green",
                4,
                0,
            ),
            ("Rotate staging keys", "infra", "idle", "", "", 1, 2),
            ("Review retries", "billing", "your_turn", "", "", 4, 1),
            (
                "Rerun the longest failing request against the staging environment",
                "webhooks",
                "failed",
                "",
                "",
                112,
                99,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let session = SessionContent::new(
                &SessionRow {
                    slug: name.into(),
                    name: name.into(),
                    docs,
                    repos: vec![SessionRepo {
                        name: repo.into(),
                        ..Default::default()
                    }],
                    summary: Some(AgentSummary {
                        state: state.into(),
                        running: state != "idle",
                        attention: if state == "unread" {
                            "unread".into()
                        } else {
                            String::new()
                        },
                        ..Default::default()
                    }),
                    sticker: symbol.into(),
                    todos: Some(TodoRollup {
                        open: todos,
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                &[Sticker {
                    id: symbol.into(),
                    symbol: symbol.into(),
                    colour: colour.into(),
                    ..Default::default()
                }],
            );
            rail = rail.child(
                row()
                    .child(div().w(px(230.)).child(activate(
                        Control::navigation(("wide", index), &session, index == 0, true),
                        name,
                    )))
                    .child(div().w(px(48.)).child(activate(
                        Control::navigation(("compact", index), &session, index == 0, false),
                        name,
                    ))),
            );
        }
        let mut options = div()
            .flex()
            .flex_col()
            .id("options")
            .role(Role::ListBox)
            .aria_label("Session results");
        let duplicates = DUPLICATES.map(|slug| SessionRow {
            name: PROJECT.into(),
            slug: slug.into(),
            repos: vec![SessionRepo {
                name: "payments-api".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        let matches = ui::session_matches("Harbour", &duplicates);
        for (index, hit) in matches.iter().enumerate() {
            let session = SessionContent::new(&duplicates[index], &[]);
            let name = DUPLICATES[index];
            let item = Control::option(
                ("option", index),
                OptionRow {
                    session: Some(&session),
                    selected: index == self.option,
                    index,
                    hit,
                    opening: index == 1 && index == self.option,
                    count: matches.len(),
                    current: index == 0,
                },
            );
            options = options.child(item.on_activate(cx.listener(move |this, _, window, cx| {
                this.focus.focus(window, cx);
                this.option = index;
                this.record(name, cx);
            })));
        }
        let menu = ui::raised_panel()
            .id("menu")
            .role(Role::Menu)
            .flex_none()
            .w(px(220.))
            .flex()
            .flex_col()
            .child(activate(
                Control::menu("edit", "Copy", MenuItem::Shortcut("C".into())),
                "Copy",
            ))
            .child(
                Control::menu("paste", "Paste", MenuItem::Shortcut("Unavailable".into()))
                    .disabled(),
            )
            .child(activate(
                Control::menu("move", "Move left", MenuItem::Action),
                "Move left",
            ))
            .child(activate(
                Control::menu("repository", "payments-api", MenuItem::Submenu),
                "payments-api",
            ))
            .child(activate(
                Control::menu("close", "Close tab", MenuItem::Destructive),
                "Close tab",
            ));
        ui::surface()
            .id("gallery")
            .role(Role::Group)
            .size_full()
            .overflow_y_scroll()
            .p_5()
            .gap_3()
            .tab_group()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(ui::heading("Workbench controls"))
            .child(ui::caption(
                "Tab to focus · Enter or Space to activate · ↑ ↓ to select a result",
            ))
            .child(format!("Activations {} · {}", self.count, self.last))
            .child(buttons)
            .children(
                ["Move documents", "A long session title that should truncate in narrow layouts"]
                    .into_iter()
                    .enumerate()
                    .map(|(i, name)| {
                        Control::checkbox_row(("move", i), name, self.moved[i])
                            .on_activate(cx.listener(move |this, _, _, cx| {
                                this.moved[i] = !this.moved[i];
                                this.record(name, cx)
                            }))
                    }),
            )
            .child(Control::checkbox_row("locked", "Moving documents", true).disabled())
            .child(
                row()
                    .child(ui::segmented(
                        "Spec",
                        "Document",
                        self.plain,
                        |tab, plain| {
                            tab.on_activate(cx.listener(move |this, _, _, cx| {
                                this.plain = plain;
                                cx.notify();
                            }))
                        },
                    ))
                    .child(activate(
                        Control::button("preview", "Preview", Button::Neutral).selected(true),
                        "Preview",
                    ))
                    .child(activate(Control::button("editing", "Edit", Button::Editing).size(KeySize::Small), "Edit"))
.child(ui::checkbox(ui::TaskState::Open))
                    .child(ui::checkbox(ui::TaskState::Skipped)),
            )
            .child(
                row().children(
                    [
                        ("Small", KeySize::Small),
                        ("Standard", KeySize::Standard),
                        ("Form", KeySize::Form),
                        ("Large", KeySize::Large),
                    ]
                    .map(|(label, size)| {
                        activate(
                            Control::button(("size", size as usize), label, Button::Primary)
                                .size(size),
                            label,
                        )
                    }),
                ),
            )
            .child(
                row()
                    .children(
                        [
                            ("Next", Button::Primary),
                            ("Keep it", Button::Strong),
                            ("Save again", Button::Neutral),
                            ("Clean up", Button::Danger),
                            ("Accept", Button::Selected),
                            ("Edit", Button::Editing),
                        ]
                        .map(|(label, strength)| {
                            Control::button(("disabled", strength as usize), label, strength)
                                .disabled()
                        }),
                    )
                    .child(ui::caption("No unsaved changes")),
            )
            .child(row().w(px(224.)).child(activate(
                Control::note(
                    "Note",
                    "Keep this key\nthrough retries".into(),
                    "Keep this key\nthrough retries",
                ),
                "Note",
            )))
            .child(activate(
                qrouton_window::document::answer_option(
                    "option",
                    "A".into(),
                    "After seven days".into(),
                    "Covers the retry window.".into(),
                    true,
                ),
                "Select A",
            ))
            .child(activate(
                qrouton_window::document::chapter(
                    "phase",
                    "Phase 3b".into(),
                    "3b".into(),
                    "Keep an independent view while another client changes the active session"
                        .into(),
                    String::new(),
                    "2/3".into(),
                    Some(ui::Stage::Agent),
                ),
                "Phase",
            ))
            .child(
                row()
                    .child(activate(Control::follow(false), "Follow"))
                    .child(activate(
                        Control::marker("position", "Phase 3b".into(), true, ui::Stage::Agent, false),
                        "Phase",
                    ))
                    .child(
                        Control::marker("complete", "All met".into(), false, ui::Stage::Met, false)
                            .disabled(),
                    ),
            )
            .child(row().children([
                activate(Control::task_box("tick", "Turn on retries", ui::TaskState::Done), "Tick"),
                activate(
                    Control::task_box("untick", "Restart the old worker", ui::TaskState::Skipped),
                    "Untick",
                ),
            ]))
            .child(activate(
                qrouton_window::document::task_row(
                    "review",
                    "Turn on retries".into(),
                    "Done".into(),
                    None,
                    false,
                    ui::TaskState::Done,
                ),
                "Review",
            ))
            .children([
                activate(
                    qrouton_window::document::task_row(
                        "open-task",
                        "Confirm retries arrive after the queue has drained and the worker has restarted".into(),
                        "".into(),
                        None,
                        true,
                        ui::TaskState::Open,
                    ),
                    "Open task",
                ),
                activate(
                    qrouton_window::document::task_row(
                        "skipped-task",
                        "Restart the old worker".into(),
                        "Not needed".into(),
                        None,
                        false,
                        ui::TaskState::Skipped,
                    ),
                    "Skipped task",
                ),
                activate(
                    qrouton_window::document::finding_row(
                        "accepted-finding",
                        "F1".into(),
                        "Two copies of the backoff rule disagree".into(),
                        Some("High impact"),
                        "Accepted",
                    ),
                    "Accepted finding",
                ),
                activate(
                    qrouton_window::document::finding_row(
                        "open-finding",
                        "F2".into(),
                        "The queue test passes with the queue switched off".into(),
                        None,
                        "",
                    ),
                    "Open finding",
                ),
            ])
            .child(
                row()
                    .child(activate(
                        Control::group_jump("jump-high", "High impact, 1 to decide".into(), "1 to decide".into()),
                        "Jump to high impact",
                    ))
                    .children(["accept", "", "defer", ""].into_iter().enumerate().map(|(i, choice)| {
                        activate(
                            Control::finding_number(("finding", i), (i + 1).to_string(), i == 1, choice),
                            "Finding",
                        )
                    }))
                    .child(activate(
                        Control::button("save", "Save again", Button::Primary),
                        "Save again",
                    ))
                    .child(activate(
                        Control::button("send", "Send answers", Button::Neutral),
                        "Send answers",
                    )),
            )
            .child(ui::raised_panel().w(px(288.)).max_w_full().child(
                ui::setting("Document updates","Review changes before saving").child(activate(Control::checkbox_row("watch", "Watch", true),"Watch"))
            ).child(ui::notice("notice").p_2().child("Document changed on disk").child(
                Control::button("retry-save","Save again",Button::Neutral).disabled()
            )))
            .child(ui::setting("Sound","When an agent needs you").child(activate(Control::switch("sound","Chime",true),"Chime"))).child(ui::raised_panel().w(px(288.)).max_w_full().child(ui::setting("Chime","Waiting for you").child(Control::switch("quiet","Chime",false).disabled())).child(activate(Control::add_item("add-label","Add sticker"),"Add sticker"))).child(dialog)
            .child(ui::cleanup_status(Some(&Ok(vec!["team/billing".into(),"team/web".into()]))))
            .child(icons)
            .child(tabs)
            .child(
                row()
                    .child(activate(
                        Control::title("title", "Switch session", PROJECT.into()),
                        PROJECT,
                    ))
                    .child(activate(
                        Control::dropdown("docs", "Documents", 8, false),
                        "Documents",
                    )),
            )
            .child(rail)
            .child(
                row()
                    .child(activate(
                        Control::button("hint", "Switch session", Button::Neutral).shortcut(
                            if cfg!(target_os = "macos") {
                                "⌘K"
                            } else {
                                "Ctrl+K"
                            },
                        ),
                        "Switch session",
                    )),
            )
            .child(activate(
                qrouton_window::overview::agent_row(
                    "agent".into(),
                    "Review · Finished".into(),
                    false,
                    "Review".into(),
                    "Finished".into(),
                    "4m 1s".into(),
                    None,
                ),
                "Review",
            ))
            .child(
                Control::disclosure("brief", "Session brief", "Brief", self.expanded).on_activate(
                    cx.listener(|this, _, _, cx| {
                        this.expanded = !this.expanded;
                        this.record("Brief", cx)
                    }),
                ),
            )
            .when(self.expanded, |el| {
                el.child(ui::caption("A sample brief for testing disclosure."))
            })
            .child(div().w(px(240.)).child(activate(
                Control::link("plan", PROJECT.into(), PROJECT.into(), Some("P2"), None),
                "Plan",
            )))
            .child(activate(
                Control::link("todo", "Todos".into(), "Todos".into(), None, Some(2)),
                "Todos",
            ))
            .child(row().child(ui::search_frame(
                "search",
                "Search sessions",
                "Harbour".into(),
                "Harbour",
                None,
            )))
            .children([464., 220.].into_iter().zip(&self.fields).map(|(width, fields)| {
                div().flex().flex_col().flex_none().w(px(width)).max_w_full().gap_3()
                    .children(fields.iter().cloned())
            }))
            .child(options)
            .children(
                [("", (0, 0)), ("receipt", (2, 8)), ("webhook", (0, 0))]
                    .into_iter()
                    .enumerate()
                    .map(|(i, (text, position))| {
                        row().id(("find-sample", i)).child(ui::find_bar(
                            ui::search_frame("query", "Find", text.into(), text, Some(position)),
                            |key, action| match action {
                                ui::FindAction::Close => activate(key, "Close Find"),
                                _ if position.1 == 0 => key.disabled(),
                                ui::FindAction::Previous => activate(key, "Previous match"),
                                ui::FindAction::Next => activate(key, "Next match"),
                            },
                        ))
                    }),
            )
            .child(menu)
    }
}
fn main() {
    gpui_platform::application().run(|cx: &mut App| {
        qrouton_window::ui::install_fonts(cx);
        qrouton_window::motion::follow_desktop(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let bounds = Bounds::centered(None, size(px(660.), px(860.)), cx);
        let window = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    focus.focus(window, cx);
                    Gallery {
                        focus,
                        fields: std::array::from_fn(|_| {
                            [
                                cx.new(|cx| ui::Input::search("Search repositories", cx)),
                                cx.new(|cx| {
                                    ui::Input::name("Name, or a ticket link", PROJECT.into(), cx)
                                }),
                                cx.new(|cx| {
                                    ui::Input::description(
                                        "Description",
                                        "Review the refund flow across the API and checkout."
                                            .into(),
                                        cx,
                                    )
                                }),
                            ]
                        }),
                        count: 0,
                        last: "Ready",
                        feedback: None,
                        expanded: true,
                        moved: [true, false],
                        plain: false,
                        tab: 0,
                        option: 1,
                    }
                })
            },
        );
        cx.spawn(async move |_| {
            window.await.expect("open gallery");
        })
        .detach();
        cx.activate(true);
    });
}
