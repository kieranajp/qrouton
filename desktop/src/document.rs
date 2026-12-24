use crate::{
    commands::Intent,
    session::View,
    strings,
    theme::*,
    ui::{self, ActionIcon, Button, Control},
    window::Workbench,
};
use gpui::{
    Context, Div, FontWeight, HighlightStyle, ListAlignment, ListOffset, ListState, MouseButton,
    Role, StyledText, div, list, prelude::*, px, rgb,
};
use qrouton_rpc::v1::Document;
use std::{collections::HashMap, ops::Range, rc::Rc, sync::Arc};

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Body,
    Heading(u8),
    Code,
    Metadata,
    Added,
    Removed,
    Hunk,
    File,
}

struct Line {
    span: Range<usize>,
    style: Style,
    number: Option<usize>,
}
struct Source {
    doc: Arc<Document>,
    lines: Vec<Line>,
    files: usize,
    additions: usize,
    deletions: usize,
}

fn hunk_start(header: &str) -> Option<(usize, usize)> {
    let mut fields = header.strip_prefix("@@ ")?.split_whitespace();
    let number = |field: &str| field.split(',').next()?.parse().ok();
    Some((
        number(fields.next()?.strip_prefix('-')?)?,
        number(fields.next()?.strip_prefix('+')?)?,
    ))
}

impl Source {
    fn new(doc: Arc<Document>) -> Self {
        let mut lines = Vec::new();
        let (mut files, mut additions, mut deletions) = (0, 0, 0);
        let mut start = 0;
        let mut hunk = None;
        let mut fenced = None;
        let mut metadata = false;
        for (i, s) in doc.text.split('\n').enumerate() {
            let line = s.trim_end_matches('\r');
            let mut from = start;
            let mut number = None;
            let style = match doc.format.as_str() {
                "markdown" => {
                    let t = line.trim_start();
                    if (i == 0 || metadata) && line == "---" {
                        metadata = !metadata;
                        Style::Metadata
                    } else if metadata {
                        Style::Metadata
                    } else if let Some(marker) = fenced {
                        if t.starts_with(marker) {
                            fenced = None;
                        }
                        Style::Code
                    } else if t.starts_with("```") || t.starts_with("~~~") {
                        fenced = Some(&t[..3]);
                        Style::Code
                    } else if let Some((prefix, _)) = line.split_once(' ')
                        && (1..=6).contains(&prefix.len())
                        && prefix.bytes().all(|c| c == b'#')
                    {
                        from += prefix.len() + 1;
                        Style::Heading(prefix.len() as u8)
                    } else {
                        Style::Body
                    }
                }
                "diff" if line.starts_with("diff --git ") => {
                    files += 1;
                    hunk = None;
                    Style::File
                }
                "diff" if line.starts_with("@@") => {
                    hunk = hunk_start(line);
                    Style::Hunk
                }
                "diff" if hunk.is_some() && line.starts_with(['+', '-', ' ']) => {
                    let (old, new) = hunk.as_mut().unwrap();
                    let deleted = line.starts_with('-');
                    let added = line.starts_with('+');
                    number = Some(if deleted { *old } else { *new });
                    *old = old.saturating_add(usize::from(!added));
                    *new = new.saturating_add(usize::from(!deleted));
                    if added {
                        additions += 1;
                        Style::Added
                    } else if deleted {
                        deletions += 1;
                        Style::Removed
                    } else {
                        Style::Code
                    }
                }
                "diff"
                    if line.starts_with("+++ ")
                        || line.starts_with("--- ")
                        || line.starts_with("index ") =>
                {
                    Style::Metadata
                }
                _ => Style::Code,
            };
            lines.push(Line {
                span: from..start + line.len(),
                style,
                number,
            });
            start += s.len() + 1;
        }
        Self {
            doc,
            lines,
            files,
            additions,
            deletions,
        }
    }
}

pub struct Reader {
    source: Rc<Source>,
    scroll: ListState,
    anchor: usize,
    end: usize,
    query: String,
    matches: Vec<Range<usize>>,
    hit: usize,
    raw: bool,
}

impl Reader {
    pub fn new(doc: Arc<Document>) -> Self {
        let source = Rc::new(Source::new(doc));
        let scroll = ListState::new(source.lines.len(), ListAlignment::Top, px(80.));
        let reader = Self {
            source,
            scroll,
            anchor: 0,
            end: 0,
            query: String::new(),
            matches: vec![],
            hit: 0,
            raw: false,
        };
        reader.locate();
        reader
    }

    pub(crate) fn supported(&self) -> bool {
        let doc = &self.source.doc;
        !doc.deck && doc.format != "assets"
    }
    pub fn refresh(&mut self, doc: Arc<Document>) {
        let old = &self.source.doc;
        if Arc::ptr_eq(old, &doc) {
            return;
        }
        let jump = doc.focus != old.focus || doc.line != old.line || doc.to != old.to;
        let top = self.scroll.logical_scroll_top();
        let query = std::mem::take(&mut self.query);
        let raw = self.raw;
        *self = Self::new(doc);
        self.raw = raw;
        self.find(&query, 0);
        if jump {
            self.locate()
        } else {
            self.scroll.scroll_to(top)
        }
    }
    fn locate(&self) {
        let line = self.source.doc.line;
        if line > 0 {
            self.reveal((line - 1) as usize)
        }
    }
    fn reveal(&self, line: usize) {
        self.scroll.scroll_to(ListOffset {
            item_ix: line.min(self.source.lines.len() - 1).saturating_sub(2),
            offset_in_item: px(0.),
        });
    }
    pub fn page(&mut self, dir: f32) {
        self.scroll
            .scroll_by(self.scroll.viewport_bounds().size.height * dir * 0.85)
    }
    pub fn find(&mut self, query: &str, step: isize) {
        if query != self.query {
            self.scroll.remeasure();
            self.query = query.into();
            self.matches.clear();
            self.hit = 0;
            if !query.is_empty()
                && let Ok(pattern) = regex::RegexBuilder::new(&regex::escape(query))
                    .case_insensitive(true)
                    .build()
            {
                self.matches
                    .extend(pattern.find_iter(&self.source.doc.text).map(|m| m.range()));
            }
        }
        if !self.matches.is_empty() {
            self.hit = (self.hit as isize + step).rem_euclid(self.matches.len() as isize) as usize;
            let found = &self.matches[self.hit];
            self.reveal(
                self.source
                    .lines
                    .partition_point(|l| l.span.end <= found.start),
            );
        }
    }
    pub fn position(&self) -> (usize, usize) {
        (
            usize::from(!self.matches.is_empty()) + self.hit,
            self.matches.len(),
        )
    }
    pub fn selected(&self) -> &str {
        &self.source.doc.text[self.selection()]
    }
    fn selection(&self) -> Range<usize> {
        self.anchor.min(self.end)..self.anchor.max(self.end)
    }
    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.end = self.source.doc.text.len();
    }
    pub fn at(&mut self, offset: usize, start: bool) {
        if self.source.doc.text.is_char_boundary(offset) {
            if start {
                self.anchor = offset;
            }
            self.end = offset;
        }
    }
}

#[derive(Default)]
pub(crate) struct Workspace {
    readers: HashMap<String, Reader>,
    companion: Option<String>,
    reading: Option<String>,
    dragging: bool,
    wide: bool,
}

impl Workspace {
    #[cfg(test)]
    pub(crate) fn reader_count(&self) -> usize {
        self.readers.len()
    }

    pub fn sync(&mut self, view: &View) {
        #[cfg(test)]
        crate::session::burst::count(|c| c.reconciliations += 1);
        let open = |id: &String| {
            view.surfaces
                .tabs
                .iter()
                .any(|t| t.kind == "document" && &t.id == id)
        };
        self.readers
            .retain(|id, _| open(id) && view.documents.contains_key(id));
        if self.companion.as_ref().is_some_and(|id| !open(id)) {
            self.companion = None;
        }
        for (id, doc) in &view.documents {
            if let Some(reader) = self.readers.get_mut(id) {
                reader.refresh(doc.clone());
            } else if open(id)
                && (view.selected_tab() == Some(id) || self.companion.as_ref() == Some(id))
            {
                self.readers.insert(id.clone(), Reader::new(doc.clone()));
            }
        }
    }

    pub fn layout(&mut self, view: &View, wide: bool) {
        self.wide = wide;
        if self.reading().is_some_and(|id| !self.visible(view, id)) {
            self.blur();
        }
    }

    pub fn visible(&self, view: &View, id: &str) -> bool {
        self.readers.get(id).is_some_and(Reader::supported)
            && (view.selected_tab() == Some(id) || self.comparison(view) == Some(id))
    }

    pub fn comparison_requested(&self, view: &View) -> bool {
        self.companion.as_deref().is_some_and(|id| {
            view.selected_tab()
                .is_some_and(|current| id != current && view.documents.contains_key(current))
        })
    }
    pub fn comparison(&self, view: &View) -> Option<&str> {
        self.companion
            .as_deref()
            .filter(|_| self.wide && self.comparison_requested(view))
    }

    fn compare(&mut self, id: &str) {
        self.companion = (self.companion.as_deref() != Some(id)).then(|| id.to_owned());
    }
    pub fn reading(&self) -> Option<&str> {
        self.reading.as_deref()
    }
    pub fn focus(&mut self, id: String) {
        self.reading = Some(id);
    }
    pub fn blur(&mut self) {
        self.reading = None;
        self.end_drag();
    }
    pub fn end_drag(&mut self) {
        self.dragging = false;
    }
    pub fn find(&mut self, id: &str, query: &str, step: isize) {
        if let Some(reader) = self.readers.get_mut(id) {
            reader.find(query, step);
        }
    }
    pub fn copy(&self, id: &str, whole: bool) -> Option<&str> {
        let reader = self.readers.get(id)?;
        let text = reader.selected();
        if text.is_empty() {
            whole.then_some(reader.source.doc.text.as_str())
        } else {
            Some(text)
        }
    }
    pub fn select_all(&mut self, id: &str) {
        if let Some(reader) = self.readers.get_mut(id) {
            reader.select_all();
        }
    }
    pub fn page(&mut self, dir: f32) {
        if let Some(reader) = self
            .reading
            .as_ref()
            .and_then(|id| self.readers.get_mut(id))
        {
            reader.page(dir);
        }
    }
    pub fn toggle_patch(&mut self, id: &str) {
        if let Some(reader) = self.readers.get_mut(id) {
            reader.raw = !reader.raw;
            reader.scroll.remeasure();
        }
    }
}

impl Workbench {
    pub fn compare(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.visible_document(id) {
            self.workspace.compare(id);
            self.reconcile_documents(cx);
            cx.notify();
        }
    }

    pub(crate) fn can_toggle_patch(&self, id: &str) -> bool {
        self.visible_document(id)
            && self.editor.finding().is_none()
            && self.workspace.readers.get(id).is_some_and(|r| {
                let source = &r.source;
                source.doc.format == "diff" && source.files > 0 && source.doc.line == 0
            })
    }
    pub(crate) fn document(&self, id: &str, compact: bool, cx: &mut Context<Self>) -> Div {
        let Some(reader) = self.workspace.readers.get(id) else {
            return div().p_4().child(
                self.view
                    .document_errors
                    .get(id)
                    .cloned()
                    .unwrap_or_else(|| "Loading document…".into()),
            );
        };
        let source = reader.source.clone();
        let doc = &source.doc;
        if !reader.supported() {
            return div().p_4().child(strings::UNSUPPORTED);
        }
        let tab = self.view.surfaces.tabs.iter().find(|t| t.id == id).unwrap();
        let name = if doc.source.is_empty() {
            tab.label.clone()
        } else {
            doc.source.clone()
        };
        let mut bar = row()
            .flex_none()
            .h(px(48.))
            .px(px(if compact { 14. } else { 22. }));
        if let Some(kind) = doc.kind.as_deref().filter(|s| !s.is_empty()) {
            bar = bar.child(tag(kind));
        }
        let copy_id = id.to_owned();
        let find_id = id.to_owned();
        let keep = id.to_owned();
        let held = self.workspace.companion.as_deref() == Some(id);
        bar = bar
            .child(
                LABEL
                    .apply(mono(small()))
                    .text_color(rgb(QUIET))
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .id("document-source")
                    .child(name.clone())
                    .tooltip(move |_, cx| cx.new(|_| ui::Tooltip(name.clone().into())).into()),
            )
            .child(self.bind(
                Control::icon("find", "Find in document", ActionIcon::Find, None),
                Intent::Find(find_id),
                cx,
            ))
            .child(self.bind(
                Control::icon(
                    "compare",
                    if held {
                        "Remove comparison"
                    } else {
                        "Keep beside another document"
                    },
                    ActionIcon::Split(held),
                    None,
                ),
                Intent::Compare(keep),
                cx,
            ))
            .child(
                self.bind(
                    Control::feedback(
                        "copy-document",
                        strings::COPY,
                        "Copied",
                        self.copied.as_ref().is_some_and(|(doc, _)| doc == id),
                    )
                    .size(ui::KeySize::Small),
                    Intent::Copy(copy_id),
                    cx,
                ),
            );
        let mut body = column()
            .flex_1()
            .overflow_hidden()
            .id(format!("document-{id}"))
            .role(Role::Document)
            .aria_label(tab.label.clone())
            .child(bar);
        let patch = doc.format == "diff";
        let raw =
            reader.raw || self.editor.finding() == Some(id) || doc.line > 0 || source.files == 0;
        if patch {
            let toggle = id.to_owned();
            let count = match source.files {
                0 => "Patch".into(),
                1 => "1 file".into(),
                n => format!("{n} files"),
            };
            body = body.child(
                row()
                    .px(px(18.))
                    .pb(px(10.))
                    .border_b_1()
                    .border_color(rgb(EDGE))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(count))
                    .child(
                        div()
                            .text_color(rgb(GREEN))
                            .child(format!("+{}", source.additions)),
                    )
                    .child(
                        div()
                            .text_color(rgb(RED))
                            .child(format!("−{}", source.deletions)),
                    )
                    .child(div().flex_1())
                    .when(self.can_toggle_patch(id), |d| {
                        d.child(self.bind(
                            Control::button(
                                "patch",
                                if raw { "Files" } else { "Raw patch" },
                                Button::Neutral,
                            ),
                            Intent::Patch(toggle),
                            cx,
                        ))
                    }),
            );
        }
        if held && self.workspace.comparison(&self.view).is_none() {
            body = body.child(
                small()
                    .px_4()
                    .pb_2()
                    .child("Kept for comparison. Open another document in a wide window."),
            );
        }
        if self.editor.finding() == Some(id) {
            let (n, total) = reader.position();
            let count = format!("{n} of {total}");
            body = body.child(
                ui::find_bar()
                    .mx_2()
                    .mb_2()
                    .child(self.search_box("Find", cx))
                    .child(
                        small()
                            .id("match-count")
                            .role(Role::Status)
                            .aria_label("Find matches")
                            .aria_value(count.clone())
                            .child(count),
                    )
                    .child(self.bind(
                        Control::icon("previous", "Previous match", ActionIcon::Previous, None),
                        Intent::Search(id.into(), -1),
                        cx,
                    ))
                    .child(self.bind(
                        Control::icon("next", "Next match", ActionIcon::Next, None),
                        Intent::Search(id.into(), 1),
                        cx,
                    ))
                    .child(self.bind(
                        Control::icon("end-find", "Close Find", ActionIcon::CloseFind, None),
                        Intent::EndFind(id.into()),
                        cx,
                    )),
            );
        }
        let selection = reader.selection();
        let found = reader.matches.get(reader.hit).cloned();
        let id = id.to_owned();
        let entity = cx.weak_entity();
        let scroll = reader.scroll.clone();
        let contents = list(scroll, move |i, _, _| {
            let line = &source.lines[i];
            let span = &line.span;
            let mut text = &source.doc.text[span.clone()];
            if patch && !raw {
                if line.style == Style::Metadata
                    || (line.style == Style::Hunk && hunk_start(text).is_some())
                {
                    return div().h(px(0.)).into_any_element();
                }
                if line.style == Style::File
                    && let Some((_, path)) = text.split_once(" b/")
                {
                    text = path;
                }
            }
            let start = span.end - text.len();
            let mut row = div().w_full().min_h(px(14.)).px(px(if patch {
                10.
            } else if compact {
                16.
            } else {
                28.
            }));
            row = if matches!(line.style, Style::Body | Style::Heading(_)) {
                PROSE.apply(row)
            } else {
                CODE.apply(mono(row))
            };
            if patch
                && !raw
                && let Some(number) = line.number
            {
                row = row.flex().gap(px(8.)).child(
                    div()
                        .w(px(25.))
                        .flex_none()
                        .text_right()
                        .text_color(rgb(DIM))
                        .child(number.to_string()),
                );
            }
            row = match line.style {
                Style::File => row
                    .bg(rgb(WELL))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(rgb(LINE)),
                Style::Heading(level) => {
                    heading_text((if level == 1 { TITLE } else { SUBHEAD }).apply(row)).py(px(6.))
                }
                Style::Added => row.bg(rgb(GREEN).opacity(0.10)).text_color(rgb(GREEN)),
                Style::Removed => row.bg(rgb(RED).opacity(0.10)).text_color(rgb(RED)),
                Style::Hunk => row.bg(rgb(WELL)).text_color(rgb(ACCENT_TEXT)).py(px(4.)),
                Style::Metadata => row.text_color(rgb(DIM)),
                _ => row,
            };
            let n = (i + 1) as i32;
            if n >= source.doc.line && n <= source.doc.to.max(source.doc.line) {
                row = row.bg(rgb(LINE));
            }
            let mut styled = StyledText::new(text.to_owned());
            for (r, color, ink) in [
                (Some(&selection), SELECTION, BRIGHT),
                (found.as_ref(), BLUE, ON_BLUE),
            ] {
                if let Some(r) = r {
                    let a = start.max(r.start);
                    let b = span.end.min(r.end);
                    if a < b {
                        styled = styled.with_highlights([(
                            a - start..b - start,
                            HighlightStyle {
                                color: Some(rgb(ink).into()),
                                background_color: Some(rgb(color).into()),
                                ..Default::default()
                            },
                        )]);
                        break;
                    }
                }
            }
            let layout = styled.layout().clone();

            let parent = entity.clone();
            let target = id.clone();
            let event = move |p, begin: bool, window: &mut gpui::Window, cx: &mut gpui::App| {
                let offset = start + layout.index_for_position(p).unwrap_or_else(|i| i);
                let _ = parent.update(cx, |this, cx| {
                    if this.composing()
                        || !this.visible_document(&target)
                        || !begin
                            && !(this.workspace.dragging
                                && this.workspace.reading() == Some(&target))
                    {
                        return;
                    }
                    if begin {
                        this.dismiss(cx);
                        this.focus.focus(window, cx);
                        this.workspace.focus(target.clone());
                        this.workspace.dragging = true;
                    }
                    if let Some(reader) = this.workspace.readers.get_mut(&target) {
                        reader.at(offset, begin);
                    }
                    cx.notify();
                });
            };
            let down = event.clone();
            let right = entity.clone();
            let target = id.clone();
            row.id(("line", i))
                .debug_selector(|| format!("document-{id}-{i}"))
                .cursor(gpui::CursorStyle::IBeam)
                .role(Role::Paragraph)
                .aria_label(text.to_owned())
                .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                    down(e.position, true, w, cx)
                })
                .on_mouse_move(move |e, w, cx| {
                    if e.pressed_button == Some(MouseButton::Left) {
                        event(e.position, false, w, cx)
                    }
                })
                .on_mouse_down(MouseButton::Right, move |e, _, cx| {
                    let _ = right.update(cx, |this, cx| {
                        if this.composing() || !this.visible_document(&target) {
                            return;
                        }
                        this.dismiss(cx);
                        this.workspace.focus(target.clone());
                        this.edit_menu(e.position, cx)
                    });
                })
                .child(div().min_w_0().flex_1().child(styled))
                .into_any_element()
        })
        .flex_1()
        .min_h_0()
        .w_full();
        div()
            .flex()
            .flex_1()
            .when(patch, |d| d.flex_grow(1.3))
            .min_w_0()
            .child(body.child(contents))
    }
}

#[test]
fn diff_gutters_use_old_lines_for_removals_and_restart_at_each_hunk() {
    let source=Source::new(Arc::new(Document{
        format:"diff".into(),
        text:"diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -40,2 +41,2 @@ fn\n context\n--- removed\n+++ added\n@@ -2 +7 @@\n+more".into(),
        ..Default::default()
    }));
    assert_eq!(
        (source.files, source.additions, source.deletions),
        (1, 2, 1)
    );
    assert_eq!(
        source
            .lines
            .iter()
            .filter_map(|line| line.number)
            .collect::<Vec<_>>(),
        [41, 41, 42, 7]
    );
}
