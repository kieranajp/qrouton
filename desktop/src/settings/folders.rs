use super::*;
use crate::setup::prompt_folder;
use crate::ui::Tip;

impl Shared {
    pub(super) fn missing(&self, cx: &App) -> bool {
        self.missing_path.as_deref() == Some(self.path.read(cx).text())
    }
    pub(super) fn invalid(&self, cx: &App) -> bool {
        [&self.name, &self.orgs, &self.path]
            .iter()
            .any(|field| field.read(cx).text().trim().is_empty())
    }
}

impl Form {
    fn derived(&self, cx: &App) -> String {
        let Some(t) = &self.base.thoughts else {
            return String::new();
        };
        let root = self.root.read(cx).text().trim();
        if root != self.base.root
            && !root.is_empty()
            && let Some(suffix) = std::path::Path::new(&t.derived).file_name()
        {
            return std::path::Path::new(root)
                .join(suffix)
                .to_string_lossy()
                .into_owned();
        }
        t.derived.clone()
    }
}
impl Settings {
    fn path(&self, field: &Entity<Input>, derived: &str, cx: &mut Context<Self>) -> Div {
        let value = field.read(cx).text();
        let label = if value.is_empty() { derived } else { value }.to_owned();
        let target = field.clone();
        let root = self.form.as_ref().is_some_and(|f| f.root == target);
        let short = root && !self.stacked;
        let full = label.clone();
        let activate = Control::feature(("path", field.entity_id()), label.clone())
            .content(|d| {
                d.w_full()
                    .h_auto()
                    .min_h(units(30.))
                    .px_0()
                    .whitespace_normal()
                    .justify_start()
                    .when(short, |d| d.min_w_0().tip(full))
                    .child(code(label).when(short, |d| {
                        d.overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis_start()
                    }))
            })
            .on_activate(cx.listener(move |this, _, w, cx| {
                if root {
                    this.editing_root = true
                } else {
                    this.editing_default = true
                }
                target.read(cx).focus.clone().focus(w, cx);
                cx.notify()
            }))
            .reveal(self.scroll());
        column()
            .min_w_0()
            .when(!short, |d| d.flex_1())
            .child(activate)
    }
    pub(super) fn choose(
        &self,
        target: Target,
        field: &Entity<Input>,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Option<ui::Action> {
        let here = self.rpc.machine.here()?;
        let mut key = Control::button(("folder", field.entity_id()), label, Button::Neutral);
        if target == Target::Root {
            key = key.track(&self.choose_root);
        }
        let field = field.clone();
        let key = key.on_activate(cx.listener(move |_, _, _, cx| {
            let result = prompt_folder(here, cx);
            let (field, target) = (field.clone(), target.clone());
            cx.spawn(async move |this, cx| {
                let result = result.await;
                let _ = this.update(cx, |this, cx| match result {
                    Ok(None) => (),
                    Ok(Some(path)) => {
                        field.update(cx, |field, cx| field.set(path, cx));
                        this.commit(&target, true, cx)
                    }
                    Err(()) => field.update(cx, |field, cx| {
                        field.error = Some(strings::FOLDER_UNUSABLE);
                        cx.notify()
                    }),
                });
            })
            .detach()
        }));
        Some(key.reveal(self.scroll()))
    }
    pub(super) fn folders(&self, f: &Form, cx: &mut Context<Self>) -> Div {
        let root_hint = if f.base.pinned.as_ref().is_some_and(|p| p.root) {
            PINNED
        } else {
            FOLDER_HINT
        };
        let mut sessions = group(strings::SESSIONS).child(
            self.setting(strings::SESSIONS_FOLDER, root_hint).child(
                row()
                    .min_w_0()
                    .gap(units(14.))
                    .when(!self.stacked, |d| d.flex_none().max_w(units(320.)))
                    .child(self.path(&f.root, "", cx))
                    .children(self.choose(Target::Root, &f.root, CHOOSE, cx)),
            ),
        );
        if self.editing_root || f.root.read(cx).error.is_some() {
            sessions = sessions.child(mono(row()).child(f.root.clone()))
        }
        sessions = sessions
            .children(self.trouble(&Target::Root, cx))
            .children(self.restart_notice(cx));
        let mut dest = group(strings::THOUGHTS_FOLDER).child(
            div()
                .text_color(rgb(DIM))
                .max_w(units(540.))
                .mb(units(15.))
                .child(THOUGHTS_HINT),
        );
        if !self.stacked {
            dest = dest.child(
                row()
                    .pb(units(8.))
                    .child(small().flex_1().child(RULE))
                    .child(small().w(units(256.)).child(DESTINATION)),
            )
        }
        for (index, r) in f.shared.iter().enumerate() {
            let missing = r.missing(cx);
            let name = only(r.orgs.read(cx).text());
            let mut description = column().child(name.clone());
            if missing {
                description = description.child(warning(MISSING_FOLDER)).when(
                    !r.editing && self.here(),
                    |d| {
                        d.child(
                            row().child(
                                Control::button(("edit-missing", index), EDIT, Button::Neutral)
                                    .size(ui::KeySize::Small)
                                    .on_activate(cx.listener(move |this, _, _, cx| {
                                        if let Some(f) = &mut this.form {
                                            f.shared[index].editing = true;
                                            cx.notify()
                                        }
                                    }))
                                    .reveal(self.scroll()),
                            ),
                        )
                    },
                )
            }
            let edit = Control::button(
                ("edit-folder", index),
                if r.editing { DONE } else { EDIT },
                Button::Neutral,
            )
            .content(|d| d.w(units(78.)))
            .on_activate(cx.listener(move |this, _, _, cx| {
                let Some(f) = &mut this.form else { return };
                let r = &mut f.shared[index];
                // An incomplete row stays open, with what it lacks.
                r.editing = !r.editing || !r.empty(cx) && r.invalid(cx);
                let target = r.target();
                this.commit(&target, true, cx);
                cx.notify()
            }))
            .reveal(self.scroll());
            let mut buttons = row()
                .gap(units(14.))
                .child(code(r.path.read(cx).text().to_owned()).flex_1())
                .child(
                    self.choose(r.target(), &r.path, FIND, cx)
                        .filter(|_| missing && !r.editing)
                        .unwrap_or(edit),
                )
                .child(
                    remove(("remove-folder", index), &name)
                        .on_activate(
                            cx.listener(move |this, _, _, cx| this.remove_shared(index, cx)),
                        )
                        .reveal(self.scroll()),
                );
            if !self.stacked {
                buttons = buttons.w(units(256.))
            }
            let label = row()
                .gap(units(14.))
                .when(!self.stacked, |d| d.flex_1())
                .child(if missing {
                    icon(Icon::Warning, GOLD)
                } else {
                    icon(Icon::Folder, DIM)
                })
                .child(description);
            dest = dest.child(
                divider(self.flow())
                    .when(self.stacked, |d| d.items_stretch())
                    .min_h(units(54.))
                    .py(units(10.))
                    .child(label)
                    .child(buttons),
            );
            if r.editing || r.path.read(cx).error.is_some() {
                dest = dest.child(
                    detail()
                        .child(
                            self.flow()
                                .child(
                                    row()
                                        .when(!self.stacked, |d| d.flex_1())
                                        .child(r.name.clone()),
                                )
                                .child(
                                    row()
                                        .when(!self.stacked, |d| d.flex_1())
                                        .child(r.orgs.clone()),
                                ),
                        )
                        .child(
                            mono(row())
                                .child(r.path.clone())
                                .when(!missing || r.editing, |d| {
                                    d.children(self.choose(r.target(), &r.path, CHOOSE, cx))
                                }),
                        )
                        .when(r.invalid(cx), |d| d.child(warning(SHARED_REQUIRED))),
                )
            }
            dest = dest.children(self.trouble(&r.target(), cx));
        }
        let derived = f.derived(cx);
        dest = dest.child(
            divider(self.flow())
                .when(self.stacked, |d| d.items_stretch())
                .py(units(11.))
                .child(
                    row()
                        .gap(units(14.))
                        .when(!self.stacked, |d| d.flex_1())
                        .child(icon(Icon::Folder, DIM))
                        .child(strings::DEFAULT_THOUGHTS_FOLDER),
                )
                .child(
                    row()
                        .when(!self.stacked, |d| d.w(units(256.)).pr(units(40.)))
                        .child(self.path(&f.thoughts, &derived, cx))
                        .children(self.choose(Target::Thoughts, &f.thoughts, CHOOSE, cx)),
                ),
        );
        if self.editing_default || f.thoughts.read(cx).error.is_some() {
            dest = dest.child(mono(row()).child(f.thoughts.clone()))
        }
        dest = dest.children(self.trouble(&Target::Thoughts, cx));
        let settled = !self.saving()
            && !f.unsaved(cx).iter().any(|(target, _)| {
                matches!(target, Target::Root | Target::Thoughts | Target::Shared(_))
            });
        if !self.restart && self.rpc.active() && settled {
            dest = dest.child(self.placement.clone())
        }
        let add = Control::add_item("add-shared", ADD_SHARED)
            .on_activate(cx.listener(|this, _, w, cx| {
                let row = Shared::new(Default::default(), cx);
                for field in [&row.name, &row.orgs, &row.path] {
                    observe(field, this.scroll(), cx)
                }
                row.name.read(cx).focus.clone().focus(w, cx);
                if let Some(f) = &mut this.form {
                    f.shared.push(row);
                    cx.notify()
                }
            }))
            .reveal(self.scroll());
        section()
            .child(sessions)
            .child(dest.child(divider(row()).pt(units(15.)).pb(units(6.)).child(add)))
            .child(self.model(cx))
    }
}

#[gpui::test]
fn repairing_missing_folder_drops_warning_without_saving_missing_flag_or_derived_path(
    cx: &mut gpui::TestAppContext,
) {
    cx.update(|cx| {
        let view = v1::SettingsView {
            thoughts: Some(v1::ThoughtsView {
                derived: "/sessions/thoughts".into(),
                roots: vec![v1::ThoughtsRow {
                    id: "team".into(),
                    path: "/missing".into(),
                    orgs: "one, two".into(),
                    missing: true,
                }],
                ..Default::default()
            }),
            ..Default::default()
        };
        let f = Form::new(view.clone(), cx);
        assert!(f.unsaved(cx).is_empty());
        let row = &f.shared[0];
        assert!(row.missing(cx));
        row.path
            .update(cx, |field, cx| field.set("/team".into(), cx));
        assert!(!row.missing(cx));
        f.root
            .update(cx, |field, cx| field.set("~/other".into(), cx));
        assert_eq!(f.derived(cx), "~/other/thoughts");
        assert!(matches!(f.draft(&Target::Thoughts, cx), Draft::Same));
        assert_eq!(
            f.shared[0].value(cx),
            v1::ThoughtsRow {
                id: "team".into(),
                path: "/team".into(),
                orgs: "one, two".into(),
                missing: false
            }
        );
    })
}
