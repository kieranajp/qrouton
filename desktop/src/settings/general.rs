use super::*;

impl Form {
    fn choice(&self, cx: &App) -> usize {
        let text = self.editor.read(cx).text();
        if !self.editor_explicit && text.is_empty() {
            return 0;
        }
        EDITORS
            .iter()
            .position(|(_, template)| !template.is_empty() && *template == text.trim())
            .unwrap_or(EDITORS.len() - 1)
    }
    pub(super) fn editor_invalid(&self, cx: &App) -> bool {
        self.choice(cx) != 0
            && shlex::split(self.editor.read(cx).text()).is_none_or(|args| {
                args.iter()
                    .map(|arg| arg.matches("{path}").count())
                    .sum::<usize>()
                    != 1
            })
    }
    fn choose_editor(&mut self, index: usize, cx: &mut App) {
        self.editor_explicit = index != 0;
        if index != EDITORS.len() - 1 {
            self.editor
                .update(cx, |field, cx| field.set(EDITORS[index].1.into(), cx));
        }
    }
}

impl Settings {
    pub(super) fn general(&self, f: &Form, cx: &mut Context<Self>) -> Div {
        let choice = f.choice(cx);
        let key = ui::MenuKey::default();
        let mut files = group(FILES).child(
            self.setting(strings::SETTINGS_EDITOR, EDITOR_HINT).child(
                row().child(
                    Control::select("editor-choice", EDITORS[choice].0.into())
                        .content(|d| d.w(units(204.)))
                        .latched(self.editor_menu)
                        .menu_key(&key)
                        .on_activate(cx.listener(|this, _, w, cx| {
                            this.open_menu(w, cx);
                            this.editor_menu = true;
                            cx.notify()
                        }))
                        .reveal(&self.menu_scroll),
                ),
            ),
        );
        if self.editor_menu {
            let mut list = column();
            for (index, (name, _)) in EDITORS.iter().enumerate() {
                list = list.child(
                    Control::menu(("editor-option", index), *name, ui::MenuItem::Action)
                        .selected(index == choice)
                        .menu_focus(&self.menu_focus)
                        .on_activate(cx.listener(move |this, _, w, cx| {
                            this.dismiss_menu(w, cx);
                            if let Some(f) = &mut this.form {
                                f.choose_editor(index, cx);
                                if index != 0 {
                                    f.editor.read(cx).focus.clone().focus(w, cx);
                                    if index == EDITORS.len() - 1 {
                                        f.editor.update(cx, |e, cx| e.select_all(cx))
                                    }
                                }
                                this.commit(&Target::Editor, true, cx);
                            }
                            cx.notify()
                        }))
                        .reveal(&self.menu_scroll),
                )
            }
            files = files.child(self.choices(key, 204., list, cx));
        }
        if choice != 0 {
            files = files.child(
                divider(self.setting(COMMAND, COMMAND_HINT)).child(
                    mono(row())
                        .min_w_0()
                        .when(!self.stacked, |d| d.flex_none().w(units(250.)))
                        .child(f.editor.clone()),
                ),
            );
            if f.editor_invalid(cx) {
                files = files.child(warning(COMMAND_ERROR))
            }
        }
        files = files.children(self.trouble(&Target::Editor, cx));
        let scale = (self.scale * 100.).round() as i32;
        let key = |caption: &'static str, name: &str, zoom: Zoom, enabled: bool| {
            let key = Control::button(format!("zoom-{caption}"), caption, Button::Neutral)
                .named(name.into());
            if enabled && self.rpc.active() {
                key.on_activate(cx.listener(move |this, _, _, cx| this.zoom(zoom, cx)))
                    .reveal(self.scroll())
            } else {
                key.disabled()
            }
        };
        let zoom = row()
            .gap(units(14.))
            .child(key(
                "−",
                SMALLER,
                Zoom::Out,
                f.base.ui_scale_steps.iter().any(|&v| v < scale),
            ))
            .child(div().w(units(46.)).text_center().child(format!("{scale}%")))
            .child(key(
                "+",
                LARGER,
                Zoom::In,
                f.base.ui_scale_steps.iter().any(|&v| v > scale),
            ));
        let chime = Control::switch("chime", strings::CHIME, f.chime)
            .on_activate(cx.listener(|this, _, _, cx| this.toggle_chime(cx)))
            .reveal(self.scroll());
        section()
            .child(files)
            .child(
                group(DISPLAY).child(self.setting(strings::INTERFACE_SIZE, ZOOM_HINT).child(zoom)),
            )
            .child(
                group(SOUND)
                    .child(
                        self.setting(strings::CHIME, strings::CHIME_HINT)
                            .child(row().child(chime)),
                    )
                    .children(self.trouble(&Target::Chime, cx)),
            )
    }
}

// Catches a preset that fills in the wrong command, and a custom command that
// choosing or typing rewrites.
#[gpui::test]
fn settings_editor_preserves_custom_quotes_and_maps_every_preset(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let mut f = Form::new(Default::default(), cx);
        let presets = [
            "nvim +{line} {path}",
            "zed {path}:{line}",
            "code -g {path}:{line}",
            "cursor -g {path}:{line}",
            "subl {path}:{line}",
        ];
        assert_eq!(presets.len(), EDITORS.len() - 2);
        for (index, template) in (1..).zip(presets) {
            f.choose_editor(index, cx);
            assert_eq!(f.choice(cx), index);
            assert_eq!(f.editor.read(cx).text(), template);
        }
        let custom = "'My Editor' --open '{path}'";
        f.editor
            .update(cx, |field, cx| field.set(custom.into(), cx));
        assert_eq!(f.choice(cx), EDITORS.len() - 1);
        f.choose_editor(EDITORS.len() - 1, cx);
        assert_eq!(f.editor.read(cx).text(), custom);
        assert!(!f.editor_invalid(cx));
        f.editor
            .update(cx, |field, cx| field.set("vi {path} {path}".into(), cx));
        assert!(f.editor_invalid(cx));
        f.choose_editor(0, cx);
        assert_eq!(f.choice(cx), 0);
        assert_eq!(f.editor.read(cx).text(), "");
    })
}
