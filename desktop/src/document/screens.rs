use super::*;
use crate::{
    artifacts::{Kind, Section},
    ui::Stage,
};

impl Section {
    pub(super) fn summary(&self) -> bool {
        self.title.eq_ignore_ascii_case("Summary")
    }
    fn caption(&self) -> String {
        if self.phase.is_some()
            && let Some((_, name)) = self.title.split_once(['—', '–', '-', ':'])
        {
            name.trim().into()
        } else {
            self.title.clone()
        }
    }
}
impl Reader {
    pub(super) fn screen(&self) -> Option<Screen> {
        (!self.review.list)
            .then(|| self.source.artifact.screens.get(self.review.index).copied())
            .flatten()
    }
    pub(super) fn chapter(&self, page: Screen) -> (String, String, String, Stage) {
        let a = &self.source.artifact;
        let agent = self.progress().map(|n| a.screens[n]);
        match page {
            Screen::Section(i) => {
                let s = &a.sections[i];
                if let Some(label) = &s.phase {
                    (
                        label.clone(),
                        s.caption(),
                        strings::checks(s.met, s.total),
                        if agent == Some(page) {
                            Stage::Agent
                        } else if s.total > 0 && s.total == s.met {
                            Stage::Met
                        } else {
                            Stage::Open
                        },
                    )
                } else {
                    (String::new(), s.title.clone(), String::new(), Stage::Other)
                }
            }
            Screen::Question(i) => {
                let q = &a.items[i];
                (
                    q.key.clone(),
                    q.title.clone(),
                    if q.answered() {
                        format!("Answered {}", q.saved.choice).trim().to_owned()
                    } else {
                        "Open".into()
                    },
                    if q.answered() {
                        Stage::Answered
                    } else {
                        Stage::Open
                    },
                )
            }
            Screen::Decision(i) => {
                let d = &a.decisions[i];
                (
                    d.key.clone(),
                    d.title.clone(),
                    strings::DECIDED.into(),
                    Stage::Met,
                )
            }
        }
    }
}

fn section(label: impl IntoElement) -> Div {
    heading(READER_SUBHEADING).child(label)
}
/// Notices drawn at once. Discarding one makes room for the next.
const LOST_SHOWN: usize = 3;

impl DocumentPane {
    /// Keeps the decisions on findings that left the audit, under its first line.
    pub(super) fn lost_findings(&self, id: &str, line: usize) -> Option<Div> {
        let r = &self.workspace.readers[id];
        let a = &r.source.artifact;
        let listed = a.kind == Some(Kind::Audit) && (r.review.list || a.items.is_empty());
        if !self.selected(id) || !listed || r.source_line(line) != a.top() {
            return None;
        }
        let lost = &self.scope().edits?.lost;
        if lost.is_empty() {
            return None;
        }
        let mut notices = column().w_full().gap(units(8.)).my(units(8.));
        for (n, finding) in lost.iter().take(LOST_SHOWN).enumerate() {
            let note = finding.answer.note.replace('\n', " ");
            let (reason, safe) = match (finding.decision(), note.is_empty()) {
                ("", _) => (strings::LOST_NOTE, format!("Your note is safe: “{note}”")),
                (decision, true) => (
                    strings::LOST_FINDING,
                    format!("Your decision is safe: {decision}"),
                ),
                (decision, false) => (
                    strings::LOST_FINDING,
                    format!("Your decision is safe: {decision}, “{note}”"),
                ),
            };
            let title = &finding.title;
            let mut actions = row().flex_wrap().gap(units(KEY_GAP));
            for (name, label, op) in [
                (
                    "copy-lost",
                    strings::COPY_DRAFT,
                    Op::CopyLost(finding.clone()),
                ),
                (
                    "discard-lost",
                    strings::DISCARD_DRAFT,
                    Op::DiscardLost(finding.clone()),
                ),
            ] {
                actions = actions.child(self.document_control(
                    id,
                    Control::button((name, n), label, Button::Neutral).size(ui::KeySize::Small),
                    op,
                ));
            }
            notices = notices.child(
                ui::notice(("lost-finding", n))
                    .aria_label(reason)
                    .gap(units(8.))
                    .p(units(14.))
                    .child(
                        secondary()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(BRIGHT))
                            .child(reason),
                    )
                    .child(secondary().child(format!("{}  {title}", finding.id)))
                    .child(secondary().text_color(rgb(BRIGHT)).child(safe))
                    .child(actions),
            );
        }
        let more = lost.len().saturating_sub(LOST_SHOWN);
        Some(notices.when(more > 0, |el| {
            el.child(secondary().child(format!("{more} more removed")))
        }))
    }
    pub(super) fn lost_answer(&self, id: &str) -> Option<gpui::Stateful<Div>> {
        let r = &self.workspace.readers[id];
        let a = &r.source.artifact;
        if r.review.plain || !r.review.list || a.kind != Some(Kind::Spec) {
            return None;
        }
        let d = &r.source.doc;
        let edits = self.scope().edits?;
        let (key, draft) = edits.conflict(&self.shown.instance, d, a, [None, None])?;
        if self.editing(id).is_some_and(|e| e.note.is_some())
            || edits.saving(key)
            || a.item(key).is_some_and(|item| item.title == draft.title)
        {
            return None;
        }
        let (heading, detail) = strings::lost_answers(edits.orphans(&self.shown.instance, d, a));
        let mut actions = row();
        for (name, label, op) in [
            ("copy-draft", strings::COPY, Op::CopyDraft(key.clone())),
            ("discard-draft", strings::DISCARD, Op::Discard(key.clone())),
        ] {
            actions = actions.child(self.document_control(
                id,
                Control::button(name, label, Button::Neutral).size(ui::KeySize::Small),
                op,
            ));
        }
        Some(
            ui::notice("review-conflict")
                .aria_label(heading.clone())
                .aria_description(detail.clone())
                .my(units(14.))
                .gap(units(8.))
                .p(units(14.))
                .child(section(heading).text_color(rgb(GOLD)))
                .child(PROSE.apply(div()).text_color(rgb(TEXT)).child(detail))
                .child(
                    secondary()
                        .text_color(rgb(BRIGHT))
                        .child(format!("{key}  {}", draft.title)),
                )
                .child(
                    PROSE
                        .apply(div())
                        .text_color(rgb(BRIGHT))
                        .child(draft.copy()),
                )
                .child(actions),
        )
    }
    pub(super) fn question_heading(&self, id: &str) -> Div {
        let r = &self.workspace.readers[id];
        let a = &r.source.artifact;
        let item = &a.items[r.review.index];
        let edits = self.scope().edits;
        let dirty = edits
            .and_then(|e| e.drafts.get(&item.key))
            .is_some_and(|d| d.title == item.title);
        let state = if dirty {
            if edits.unwrap().pending() {
                "Saving".to_owned()
            } else {
                strings::NOT_SAVED.into()
            }
        } else if item.answered() {
            if let ui::TabIcon::Badge(badge) = &self.shown.names[id].icon {
                format!("Saved in {badge}")
            } else {
                strings::SAVED.into()
            }
        } else {
            "Open".into()
        };
        row()
            .flex_wrap()
            .child(secondary().child(format!(
                "Question {} of {}",
                r.review.index + 1,
                a.items.len()
            )))
            .child(div().flex_1())
            .child(
                secondary()
                    .id("question-status")
                    .role(Role::Status)
                    .aria_label(state.clone())
                    .child(state),
            )
            .when(dirty && edits.is_some_and(|e| e.retryable()), |d| {
                d.child(
                    self.document_control(
                        id,
                        Control::button("retry-answer", strings::TRY_AGAIN, Button::Strong)
                            .size(ui::KeySize::Small),
                        Op::Save,
                    ),
                )
            })
    }
    fn chapter_row(&self, id: &str, n: usize, margin: f32) -> Div {
        let r = &self.workspace.readers[id];
        let a = &r.source.artifact;
        let page = a.screens[n];
        let (key, title, status, stage) = r.chapter(page);
        let mut frame = column().w_full().px(units((margin - 14.).max(0.)));
        let head = |d: Div| d.mx(units(14.)).mt(units(26.)).mb(units(8.));
        if n == 0 {
            frame = frame.children(self.lost_answer(id));
            if a.kind == Some(Kind::Plan) {
                let met: usize = a.sections.iter().map(|s| s.met).sum();
                let total: usize = a.sections.iter().map(|s| s.total).sum();
                if a.sections.iter().any(|s| s.phase.is_some()) {
                    let caption = if total == 0 {
                        strings::NO_CHECKS.to_owned()
                    } else {
                        format!("{met} of {total} checks met")
                    };
                    frame = frame.child(head(
                        row()
                            .flex_wrap()
                            .child(section("Phases"))
                            .child(div().flex_1())
                            .child(secondary().child(caption)),
                    ));
                }
            } else if a.items.is_empty() {
                frame = frame.child(head(secondary().child(strings::NO_OPEN_QUESTIONS)));
            } else {
                let answered = a.items.iter().filter(|q| q.answered()).count();
                let mut count = row().flex_wrap().child(
                    PROSE
                        .apply(div())
                        .child(format!("{answered} of {} answered", a.items.len())),
                );
                if let Some(next) = a.items.iter().position(|q| !q.answered()) {
                    count = count.child(
                        self.document_control(
                            id,
                            Control::button("next-question", "Next question", Button::Neutral)
                                .size(ui::KeySize::Small),
                            Op::At(next),
                        ),
                    );
                }
                frame = frame
                    .child(head(count))
                    .child(head(section("Open questions")));
            }
        }
        let mut description = String::new();
        let mut caption = status.clone();
        let mut progress = None;
        match page {
            Screen::Section(i) if a.sections[i].phase.is_some() => {
                let s = &a.sections[i];
                if s.total > 0 {
                    caption = format!("{}/{}", s.met, s.total);
                }
                progress = Some(stage);
            }
            Screen::Decision(j) => {
                if j == 0 {
                    frame = frame.child(head(section("Decisions")));
                }
                description = r.source.decision_details[j].clone();
                caption = if description.lines().count() > 1 {
                    format!("{} decisions", description.lines().count())
                } else {
                    String::new()
                };
            }
            _ => (),
        }
        let label = format!("{key} {title} {status}").trim().to_owned();
        let entry = chapter(
            format!("chapter-{n}"),
            label,
            if matches!(page, Screen::Decision(_)) && key.is_empty() {
                "–".into()
            } else {
                key
            },
            title,
            description,
            caption,
            progress,
        );
        // The agent's phase is raised, so no rule touches it.
        let raised = r.progress().is_some_and(|at| n == at || n == at + 1);
        frame
            .child(
                div()
                    .mx(units(14.))
                    .h(units(1.))
                    .when(!raised, |d| d.bg(rgb(0xffffff).opacity(0.07))),
            )
            .child(
                div()
                    .child(self.document_control(id, entry, Op::At(n)))
                    .child(
                        self.workspace
                            .measurement
                            .line(id, &r.scroll, a.range(page).start),
                    ),
            )
    }
    pub(super) fn screen_line(
        &self,
        id: &str,
        i: usize,
        margin: f32,
        mark: bool,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let r = &self.workspace.readers[id];
        let a = &r.source.artifact;
        let hidden = || Some(div().h_0().into_any_element());
        let block = &r.source.blocks[i];
        let hit = !r.hits(i).is_empty();
        let mut body = column().w_full().px(units(margin));
        if a.kind == Some(Kind::Research) {
            let (n, s) = a
                .sections
                .iter()
                .enumerate()
                .find(|(_, s)| s.lines.contains(&i))?;
            if s.summary() && !mark && i == s.lines.start {
                let title = r.found(i, &[&s.title])?.swap_remove(0);
                return Some(
                    column()
                        .w_full()
                        .px(units((margin - 14.).max(0.)))
                        .pt(units(18.))
                        .child(
                            secondary()
                                .px(units(margin.min(14.)))
                                .pt(units(14.))
                                .pb(units(3.))
                                .bg(rgb(SHELL))
                                .child(title),
                        )
                        .into_any_element(),
                );
            }
            if !s.summary() {
                let open = r.review.opened(n);
                if i == s.lines.start {
                    if mark {
                        return None;
                    }
                    let title = r.found(i, &[&s.title])?.swap_remove(0);
                    let end = r.source.lines[s.lines.end - 1].span.end;
                    let hits = overlapping(&r.matches, &(r.source.lines[i].span.start..end)).len();
                    let (detail, ink) = if hits > 0 && !open {
                        (strings::matches(hits), ACCENT_TEXT)
                    } else if s.title.eq_ignore_ascii_case("Open questions") {
                        (s.total.to_string(), DIM)
                    } else {
                        (String::new(), DIM)
                    };
                    let key =
                        Control::section_toggle(format!("section-{n}"), title, detail, ink, open);
                    return Some(
                        body.child(
                            div()
                                .border_t_1()
                                .border_color(rgb(0xffffff).opacity(0.07))
                                .child(self.document_control(id, key, Op::At(n))),
                        )
                        .into_any_element(),
                    );
                }
                if !open {
                    return hidden();
                }
            }
            return None;
        }
        if r.review.list {
            if let Some(n) = a.screens.iter().position(|&p| a.range(p).start == i) {
                return Some(self.chapter_row(id, n, margin).into_any_element());
            }
            if let Some(s) = a.sections.iter().find(|s| s.lines.contains(&i)) {
                if a.introduction.as_ref() == Some(&s.lines) && (mark || hit || i != s.lines.start)
                {
                    return None;
                }
                return hidden();
            }
            return None;
        }
        let page = r.screen()?;
        let range = a.range(page);
        if !range.contains(&i) {
            return hidden();
        }
        if mark {
            return None;
        }
        if i == range.start && !matches!(page, Screen::Question(_)) {
            let (key, title, status, stage) = r.chapter(page);
            let phase = matches!(page, Screen::Section(_)) && !key.is_empty();
            let name = if phase {
                format!(
                    "Phase {key} of {}",
                    a.sections.iter().filter(|s| s.phase.is_some()).count()
                )
            } else {
                key
            };
            let [place, title] = r.found(i, &[&name, &title])?.try_into().ok()?;
            if status.is_empty() {
                // The height of the line that other screens have above the title.
                body = body.pt(units(5. + BODY.1 + 7.));
            } else {
                let status = if phase && stage == Stage::Met {
                    "Met".into()
                } else {
                    status
                };
                body = body.pt(units(5.)).child(
                    row()
                        .child(
                            secondary()
                                .when(phase, |d| d.text_color(rgb(PLAN)))
                                .child(place),
                        )
                        .child(div().flex_1())
                        .when(phase, |d| d.child(ui::stage_square(stage)))
                        .child(secondary().child(status)),
                );
            }
            return Some(
                body.gap(units(7.))
                    .child(heading(READER_TITLE).child(title))
                    .into_any_element(),
            );
        }
        if let Screen::Section(n) = page {
            let s = &a.sections[n];
            if s.verify == Some(i) {
                let verify = r.found(i, &["Verify"])?.swap_remove(0);
                return Some(
                    body.mt(units(SUBSECTION_BEFORE))
                        .child(
                            row()
                                .child(section(verify).text_color(rgb(PLAN)))
                                .child(secondary().child(strings::checks(s.met, s.total))),
                        )
                        .into_any_element(),
                );
            }
            if let Some(range) = s.files.iter().find(|t| t.contains(&i)) {
                if range.start == i && !hit {
                    return Some(
                        body.mt(units(SUBSECTION_BEFORE))
                            .mb(units(SUBSECTION_AFTER))
                            .child(
                                section(format!(
                                    "{} file{}",
                                    range.len() - 2,
                                    if range.len() == 3 { "" } else { "s" }
                                ))
                                .text_color(rgb(PLAN)),
                            )
                            .into_any_element(),
                    );
                }
                if range.start < i
                    && r.renders_hits(i)
                    && let Some((path, description)) = block.file_parts()
                {
                    let render = |block: &Block, line| {
                        self.page_row(
                            id,
                            i,
                            block,
                            line,
                            Marks {
                                hits: r.hits(i),
                                active: r.matches.get(r.hit),
                                selected: r.selection_on(i),
                                plan: true,
                                ..Default::default()
                            },
                            cx,
                        )
                    };
                    return Some(
                        body.child(
                            column()
                                .border_t_1()
                                .border_color(rgb(0xffffff).opacity(0.07))
                                .pt(units(11.))
                                .pb(units(12.))
                                .gap(units(3.))
                                .child(
                                    div()
                                        .id(("file-path", i))
                                        .debug_selector(|| format!("file-path-{i}"))
                                        .child(render(
                                            &path,
                                            Metrics(13., 20.)
                                                .apply(mono(div()))
                                                .text_color(rgb(QUIET)),
                                        )),
                                )
                                .child(div().id(("file-change", i)).child(render(
                                    &description,
                                    Metrics(14., 21.).apply(div()).text_color(rgb(ON_KEY)),
                                ))),
                        )
                        .into_any_element(),
                    );
                }
            }
        }
        None
    }
}

pub fn chapter(
    id: impl Into<gpui::ElementId>,
    name: String,
    label: String,
    caption: String,
    detail: String,
    status: String,
    progress: Option<Stage>,
) -> Control {
    let agent = progress == Some(Stage::Agent);
    Control::feature(id, name).content(|d| {
        d.w_full()
            .h_auto()
            .min_h(units(44.))
            .px(units(14.))
            .py(units(8.))
            .whitespace_normal()
            .gap(units(12.))
            .justify_start()
            .when(agent, |d| d.bg(rgb(RAISED)).rounded(units(RADIUS)))
            .when(!label.is_empty(), |d| {
                d.child(mono(secondary()).min_w(units(24.)).child(label))
            })
            .child(
                column()
                    .flex_1()
                    .child(PROSE.apply(div()).child(caption).when(agent, |d| {
                        d.font_weight(FontWeight::SEMIBOLD).text_color(rgb(BRIGHT))
                    }))
                    .when(!detail.is_empty(), |d| {
                        d.child(secondary().line_height(units(19.)).child(detail))
                    }),
            )
            .children(progress.map(ui::stage_square))
            .when(!status.is_empty(), |d| {
                d.child(secondary().flex_none().child(status))
            })
            .child(icon(Icon::Right, QUIET))
    })
}

/// Catches an unstarted phase, an open question or a plain section that looks finished.
#[test]
fn an_unstarted_phase_is_not_drawn_as_met() {
    let plan = "# P\n## Phase 1 — A\n### Verify\n- [x] a\n## Phase 2 — B\n### Verify\n- [ ] b\n\
                ## Phase 3 — C\n### Verify\n- [ ] c\n## Phase 4 — D\n## Notes\nx\n";
    let spec = "# S\n## Open questions\n### Q1 — A?\nAnswer: B\n### Q2 — B?\nAnswer:\n\
                ## Decisions\n### Q3 — C?\nChosen: D\n";
    let stages = |kind: &str, text: &str| {
        let doc = Document {
            text: text.into(),
            format: "markdown".into(),
            kind: Some(kind.into()),
            ..Default::default()
        };
        let reader = Reader::new(doc.into());
        let screens = reader.source.artifact.screens.iter();
        screens
            .map(|&page| reader.chapter(page).3)
            .collect::<Vec<_>>()
    };
    use Stage::*;
    assert!(stages("PLAN", plan) == [Met, Agent, Open, Open, Other]);
    assert!(stages("SPEC", spec) == [Answered, Open, Met]);
}
