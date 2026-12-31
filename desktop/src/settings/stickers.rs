use super::*;
use ui::{COLOURS, SYMBOLS, glyph, ink};

impl Form {
    pub(super) fn invalid_mark(&self, index: usize, cx: &App) -> bool {
        let s = &self.stickers[index];
        s.seen.is_some() && s.empty(cx)
            || self.stickers.iter().enumerate().any(|(i, other)| {
                i != index && s.symbol == other.symbol && s.colour == other.colour
            })
    }
    pub(super) fn sticker_invalid(&self, cx: &App) -> bool {
        (0..self.stickers.len()).any(|i| self.invalid_mark(i, cx))
    }
    fn unused(&self) -> Option<(&'static str, &'static str)> {
        SYMBOLS
            .iter()
            .flat_map(|&(symbol, _, _)| COLOURS.iter().map(move |&(colour, _)| (symbol, colour)))
            .find(|&(symbol, colour)| {
                !self
                    .stickers
                    .iter()
                    .any(|s| s.colour == colour && s.symbol == symbol)
            })
    }
    pub(super) fn remove_mark(&mut self, index: usize) -> Sticker {
        let removed = self.stickers.remove(index);
        if index < self.selected || self.selected == self.stickers.len() {
            self.selected = self.selected.saturating_sub(1)
        }
        removed
    }
}
impl Sticker {
    pub(super) fn name<'a>(&self, cx: &'a App) -> &'a str {
        match self.label.read(cx).text().trim() {
            "" => UNTITLED,
            name => name,
        }
    }
}
impl Settings {
    fn palette(&self, s: &Sticker, colour: bool, cx: &mut Context<Self>) -> Div {
        let names = if colour {
            COLOURS.iter().map(|c| c.0).collect::<Vec<_>>()
        } else {
            SYMBOLS.iter().map(|s| s.0).collect()
        };
        let mut grid = row()
            .gap(units(if colour { 6. } else { 4. }))
            .flex_wrap()
            .mt(units(1.));
        for name in names {
            let selected = if colour {
                s.colour == name
            } else {
                s.symbol == name
            };
            let key = Control::feature(format!("swatch-{name}"), name)
                .quiet_when(selected)
                .selected(selected)
                .content(|d| {
                    d.px_0()
                        .w(units(if colour { 35. } else { 31. }))
                        .h(units(31.))
                        .when(colour, |d| d.bg(rgb(ink(name))))
                        .when(!colour, |d| {
                            d.when(selected, |d| d.bg(rgb(EDGE)))
                                .child(glyph(name, ink(&s.colour)))
                        })
                        .when(colour || selected, |d| {
                            d.border_b(units(4.)).border_color(rgb(if selected {
                                if colour { BRIGHT } else { BLUE }
                            } else {
                                WELL_DEEP
                            }))
                        })
                });
            grid = grid.child(
                key.on_activate(cx.listener(move |this, _, _, cx| {
                    if let Some(f) = &mut this.form
                        && let Some(s) = f.stickers.get_mut(f.selected)
                    {
                        if colour {
                            s.colour = name.into()
                        } else {
                            s.symbol = name.into()
                        }
                        let target = s.target();
                        this.commit(&target, true, cx);
                        cx.notify()
                    }
                }))
                .reveal(self.scroll()),
            );
        }
        grid
    }
    pub(super) fn stickers(&self, f: &Form, cx: &mut Context<Self>) -> Div {
        let mut list = column().when(!self.stacked, |d| d.flex_1());
        for (index, s) in f.stickers.iter().enumerate() {
            let active = f.selected == index;
            let label = s.name(cx);
            let warn = f.invalid_mark(index, cx) || self.troubled(&s.target());
            let key = Control::feature(("sticker", index), label.to_owned())
                .quiet_when(active)
                .selected(active)
                .content(|d| {
                    d.px(units(10.))
                        .gap(units(11.))
                        .justify_start()
                        .flex_1()
                        .min_w_0()
                        .h(units(44.))
                        .child(glyph(&s.symbol, ink(&s.colour)))
                        .child(div().truncate().child(label.to_owned()))
                        .when(warn, |d| d.child(icon(Icon::Warning, GOLD)))
                });
            list = list.child(
                row()
                    .pr(units(6.))
                    .rounded(units(RADIUS))
                    .when(active, |d| d.bg(rgb(RAISED)))
                    .child(
                        key.on_activate(cx.listener(move |this, _, _, cx| {
                            if let Some(f) = &mut this.form {
                                f.selected = index;
                                cx.notify()
                            }
                        }))
                        .reveal(self.scroll()),
                    )
                    .child(
                        remove(("remove-sticker", index), label)
                            .on_activate(
                                cx.listener(move |this, _, _, cx| this.remove_sticker(index, cx)),
                            )
                            .reveal(self.scroll()),
                    ),
            );
        }
        let add = Control::add_item("add-sticker", ADD_STICKER);
        let add = if let Some((symbol, colour)) = f.unused() {
            add.on_activate(cx.listener(move |this, _, w, cx| {
                let s = Sticker::new(
                    v1::Sticker {
                        symbol: symbol.into(),
                        colour: colour.into(),
                        ..Default::default()
                    },
                    cx,
                );
                observe(&s.label, this.scroll(), cx);
                s.label.read(cx).focus.clone().focus(w, cx);
                if let Some(f) = &mut this.form {
                    f.selected = f.stickers.len();
                    f.stickers.push(s);
                    cx.notify()
                }
            }))
            .reveal(self.scroll())
        } else {
            add.disabled()
        };
        list = list
            .child(divider(row()).pt(units(15.)).child(add))
            .child(small().mt(units(28.)).child(REMOVE_HINT));
        let mut body = self
            .flow()
            .gap(units(18.))
            .when(!self.stacked, |d| d.items_start())
            .child(list);
        if let Some(s) = f.stickers.get(f.selected) {
            body = body.child(
                detail()
                    .w(units(276.))
                    .max_w_full()
                    .pt(units(16.))
                    .pb(units(20.))
                    .gap(units(6.))
                    .child(strings::MEANING)
                    .child(row().child(s.label.clone()))
                    .when(f.invalid_mark(f.selected, cx), |d| {
                        d.child(warning(STICKER_ERROR))
                    })
                    .child(div().mt(units(8.)).child(strings::COLOUR))
                    .child(self.palette(s, true, cx))
                    .child(div().mt(units(8.)).child(strings::SYMBOL))
                    .child(self.palette(s, false, cx))
                    .children(self.trouble(&s.target(), cx)),
            )
        }
        column()
            .flex_none()
            .gap(units(14.))
            .child(div().text_color(rgb(DIM)).child(STICKER_HINT))
            .child(body)
    }
}

#[test]
fn palette_matches_go_config_across_the_language_boundary() {
    let list = |source: &'static str, name: &str| {
        let (_, rest) = source.split_once(name).unwrap();
        let (names, _) = rest.split_once('}').unwrap();
        names.split('"').skip(1).step_by(2).collect::<Vec<_>>()
    };
    let colours = list(
        include_str!("../../../internal/theme/theme.go"),
        "var stickerColours = []string{",
    );
    let symbols = list(
        include_str!("../../../internal/config/strings.go"),
        "var stickerSymbols = []string{",
    );
    assert_eq!(colours, COLOURS.map(|c| c.0));
    assert_eq!(symbols, SYMBOLS.map(|s| s.0));
}
#[gpui::test]
fn exhausted_palette_releases_removed_pair_without_reassigning_ids(cx: &mut gpui::TestAppContext) {
    cx.update(|cx| {
        let mut f = Form::new(Default::default(), cx);
        for i in 0..COLOURS.len() * SYMBOLS.len() {
            let (symbol, colour) = f.unused().unwrap();
            f.stickers.push(Sticker::new(
                v1::Sticker {
                    id: i.to_string(),
                    symbol: symbol.into(),
                    colour: colour.into(),
                    label: "meaning".into(),
                },
                cx,
            ))
        }
        assert!(f.unused().is_none());
        f.selected = 1;
        f.remove_mark(1);
        assert_eq!(f.stickers[f.selected].id, "2");
        assert_eq!(f.unused(), Some(("star", "sapphire")));
        f.stickers.push(Sticker::new(Default::default(), cx));
        assert_eq!(f.stickers[0].value(cx).id, "0");
        assert_eq!(f.stickers.last().unwrap().value(cx).id, "");
    })
}
