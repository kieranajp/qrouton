use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use qrouton_rpc::v1::Document;
use regex::Regex;
use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::LazyLock,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Research,
    Plan,
    Spec,
    Audit,
    Todo,
}

impl Kind {
    pub fn of(doc: &Document) -> Option<Self> {
        if doc.format != "markdown" || doc.deck {
            return None;
        }
        Some(match doc.kind.as_deref()? {
            "RESEARCH" => Self::Research,
            "PLAN" => Self::Plan,
            "SPEC" => Self::Spec,
            "AUDIT" => Self::Audit,
            "TODO" => Self::Todo,
            _ => return None,
        })
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Research => "Research",
            Self::Plan => "Plan",
            Self::Spec => "Spec",
            Self::Audit => "Findings",
            Self::Todo => "To-dos",
        }
    }
}

#[derive(Default, Debug)]
pub struct Section {
    pub title: String,
    pub lines: Range<usize>,
    pub phase: Option<String>,
    pub met: usize,
    pub total: usize,
    pub verify: Option<usize>,
    pub files: Vec<Range<usize>>,
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub choice: String,
    pub note: String,
}

#[derive(Debug)]
pub struct Field {
    pub name: String,
    pub value: String,
    pub lines: Range<usize>,
}

impl Field {
    /// Where a finding shows the field, and whether that is among its details.
    fn place(&self) -> (bool, usize) {
        match self.name.as_str() {
            "Evidence" => (false, 0),
            "Locations" => (false, 1),
            "Proposed fix" => (false, 2),
            "Behaviour risk" => (false, 3),
            "Verdict" => (true, 0),
            "Confidence" => (true, 1),
            "Source" => (true, 2),
            "Tell" => (true, 3),
            "Impact" => (true, 4),
            _ => (false, 4),
        }
    }
    pub fn detail(&self) -> bool {
        self.place().0
    }
}

/// A pull request on GitHub, by its full name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PullRef {
    pub repo: String,
    pub number: i32,
}

impl PullRef {
    /// A bare number names no repository, so it finds nothing.
    fn find(text: &str) -> Option<Self> {
        PULL.captures_iter(text).find_map(|m| {
            let repo = m.name("path").or(m.name("short"))?.as_str();
            let number = m.name("page").or(m.name("number"))?.as_str();
            let name = repo.split_once('/')?.1;
            Some(Self {
                repo: repo.into(),
                number: number.parse().ok()?,
            })
            .filter(|_| !matches!(name, "." | ".."))
        })
    }
}

#[derive(Debug)]
pub struct Item {
    pub key: String,
    /// The number the document gives the item. Unlike `key`, two findings can share it.
    pub id: String,
    pub title: String,
    pub lines: Range<usize>,
    /// A finding's lines in the order it is read. Empty for everything else.
    pub order: Vec<usize>,
    pub group: String,
    pub impact: Option<&'static str>,
    pub fields: Vec<Field>,
    /// The first pull request that a to-do names in its title, or else in its place.
    pub pull: Option<PullRef>,
    pub options: Vec<(usize, String)>,
    option_text: Vec<String>,
    pub saved: Answer,
    pub answer_line: Option<usize>,
    write: Range<usize>,
    label: &'static str,
    source: String,
    /// Another item has the same section and text, so the two cannot be told apart.
    pub(crate) twin: bool,
}

pub(crate) fn task_note(note: &str) -> String {
    note.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" — ", " – ")
}

impl Item {
    fn reading_order(&self) -> Vec<usize> {
        let end = self.answer_line.unwrap_or(self.lines.end);
        let first = self.fields.first().map_or(end, |f| f.lines.start);
        let mut fields: Vec<_> = self.fields.iter().collect();
        fields.sort_by_key(|field| field.place());
        let (details, shown): (Vec<&Field>, Vec<_>) = fields.into_iter().partition(|f| f.detail());
        (self.lines.start..first)
            .chain(shown.iter().flat_map(|f| f.lines.clone()))
            .chain(self.answer_line)
            .chain(details.iter().flat_map(|f| f.lines.clone()))
            .chain(end + 1..self.lines.end)
            .collect()
    }
    /// What identifies the item besides its key and title, without its answer.
    pub(crate) fn context(&self) -> &str {
        if self.label == "Todo" {
            &self.key
        } else {
            &self.source
        }
    }
    /// What an audit says under the finding's heading, so without its number.
    pub(crate) fn body(&self) -> &str {
        self.source.split_once('\n').map_or("", |(_, body)| body)
    }
    /// Whether this is surely the same item as `old`, with the same answer.
    pub(crate) fn same(&self, old: &Item) -> bool {
        !self.twin
            && !old.twin
            && self.key == old.key
            && self.title == old.title
            && self.context() == old.context()
            && self.saved == old.saved
    }
    /// The answer as it reads back once it is saved.
    pub(crate) fn settled(&self, value: &Answer) -> Answer {
        let note = if self.label == "Todo" {
            task_note(&value.note)
        } else {
            value.note.trim().replace("\r\n", "\n")
        };
        Answer {
            choice: value.choice.clone(),
            note,
        }
    }
    pub fn answered(&self) -> bool {
        match self.label {
            "Todo" => self.saved.choice != "open",
            "Triage" => !self.saved.choice.is_empty(),
            _ => !self.saved.choice.is_empty() || !self.saved.note.is_empty(),
        }
    }
    pub fn option(&self, choice: &str) -> Option<&str> {
        self.options
            .iter()
            .position(|(_, letter)| letter == choice)
            .map(|n| self.option_text[n].as_str())
    }
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().rev().find(|f| f.name == name)
    }
    pub fn accepts(&self, choice: &str) -> bool {
        match self.label {
            "Todo" => matches!(choice, "open" | "done" | "skipped"),
            "Triage" => matches!(choice, "accept" | "reject" | "defer"),
            _ => self.options.iter().any(|(_, option)| option == choice),
        }
    }
    pub fn replace(&self, source: &str, value: &Answer) -> Option<String> {
        if !(value.choice.is_empty() || self.accepts(&value.choice)) {
            return None;
        }
        let mut text = source.to_owned();
        let note = value.note.trim();
        let newline = if source.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let mut next = String::new();
        if self.label == "Todo" {
            let state = match value.choice.as_str() {
                "done" => "x",
                "skipped" => "-",
                _ => " ",
            };
            next = format!("[{state}] {}", self.title);
            if !note.is_empty() {
                next.push_str(" — ");
                next.push_str(&task_note(note));
            }
        } else {
            if self.write.is_empty() {
                next.push_str(newline);
                next.push_str(newline);
            }
            next.push_str(self.label);
            next.push(':');
            if !value.choice.is_empty() {
                next.push(' ');
                next.push_str(&value.choice);
            }
            if !note.is_empty() {
                let first = note.lines().next()?.trim();
                let ambiguous = if self.label == "Answer" {
                    first.len() == 1 && first.as_bytes()[0].is_ascii_uppercase()
                } else {
                    self.accepts(first)
                };
                next.push_str(
                    if ambiguous
                        || first.starts_with("```")
                        || first.starts_with("~~~")
                        || !value.choice.is_empty()
                    {
                        newline
                    } else {
                        " "
                    },
                );
                next.push_str(&note.lines().collect::<Vec<_>>().join(newline));
            }
        }
        text.replace_range(self.write.clone(), &next);
        Some(text)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Section(usize),
    Question(usize),
    Decision(usize),
}

#[derive(Debug)]
pub struct Decision {
    pub title: String,
    pub key: String,
    pub lines: Range<usize>,
    pub chosen: Option<usize>,
}

#[derive(Default, Debug)]
pub struct Artifact {
    pub kind: Option<Kind>,
    pub sections: Vec<Section>,
    pub screens: Vec<Screen>,
    pub decisions: Vec<Decision>,
    pub items: Vec<Item>,
    pub list_lines: Vec<usize>,
    pub title_line: Option<usize>,
    pub introduction: Option<Range<usize>>,
    pub diagrams: Vec<Range<usize>>,
    pub metadata: Range<usize>,
    pub code: Vec<Range<usize>>,
}

#[derive(Default)]
struct Heading {
    level: u8,
    at: usize,
    title: String,
}

struct Markdown<'a> {
    lines: Vec<&'a str>,
    starts: Vec<usize>,
    heads: Vec<Heading>,
    tables: Vec<Range<usize>>,
    bullets: Vec<Range<usize>>,
    literal: HashSet<usize>,
}

static PHASE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^Phase\s+(\d+[a-z]?)\s*[—–:-]\s*\S").unwrap());
static ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([QF]\d+)\s*[—–:-]\s*(\S.*)$").unwrap());
static ANSWER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^Answer(?:\s*\([^)]*\))?:[ \t]?(.*)$").unwrap());
static OPTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*[-+*]\s+([A-Z])\.\s+").unwrap());
/// `owner/repo#12`, or the address of a pull request on GitHub.
static PULL: LazyLock<Regex> = LazyLock::new(|| {
    let repo = "[A-Za-z0-9][A-Za-z0-9-]*/[A-Za-z0-9._-]+";
    let address =
        format!(r"(?i:(?:https?://)?(?:www\.)?github\.com)/(?<path>{repo})/pull/(?<page>[0-9]+)\b");
    let short = format!(r"(?<short>{repo})#(?<number>[0-9]+)\b");
    Regex::new(&format!(r"(?:^|[^\w./#@-])(?:{address}|{short})")).unwrap()
});
static BOX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:[-+*]|\d+[.)])\s+(\[([^\]])\])\s+(\S.*)$").unwrap());

impl Artifact {
    pub fn parse(doc: &Document) -> Self {
        if doc.format != "markdown" || doc.deck {
            return Self::default();
        }
        let mut result = Self {
            kind: Kind::of(doc),
            ..Default::default()
        };
        let mut md = Markdown {
            lines: doc
                .text
                .split('\n')
                .map(|s| s.trim_end_matches('\r'))
                .collect(),
            starts: std::iter::once(0)
                .chain(doc.text.match_indices('\n').map(|(i, _)| i + 1))
                .collect(),
            heads: vec![],
            bullets: vec![],
            tables: vec![],
            literal: HashSet::new(),
        };
        let mut depth = 0usize;
        let mut heading = None::<Heading>;
        let opts = Options::ENABLE_GFM
            | Options::ENABLE_TABLES
            | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
        for (event, span) in Parser::new_ext(&doc.text, opts).into_offset_iter() {
            match event {
                Event::Start(tag) => {
                    let lines = || md.line(span.start)..md.line(span.end.saturating_sub(1)) + 1;
                    match tag {
                        Tag::Heading { level, .. } if depth == 0 => {
                            heading = Some(Heading {
                                level: level as u8,
                                at: md.line(span.start),
                                ..Default::default()
                            })
                        }
                        Tag::CodeBlock(kind) => {
                            let range = lines();
                            if depth == 0
                                && matches!(kind,CodeBlockKind::Fenced(info) if info.split_whitespace().next()==Some("d2"))
                            {
                                result.diagrams.push(range.clone());
                            }
                            md.literal.extend(range.clone());
                            result.code.push(range);
                        }
                        Tag::MetadataBlock(_) => result.metadata = lines(),
                        Tag::Table(_) if depth == 0 => md.tables.push(lines()),
                        Tag::Item => md.bullets.push(lines()),
                        _ => (),
                    }
                    depth += 1;
                }
                Event::End(tag) => {
                    depth -= 1;
                    if matches!(tag, TagEnd::Heading(_))
                        && let Some(mut head) = heading.take()
                    {
                        head.title = head.title.trim().to_owned();
                        md.heads.push(head);
                    }
                }
                Event::Text(s) | Event::Code(s) => {
                    if let Some(head) = heading.as_mut() {
                        head.title.push_str(&s);
                    }
                }
                _ => (),
            }
        }
        result.title_line = md.heads.iter().find(|h| h.level == 1).map(|h| h.at);
        for (pos, head) in md.heads.iter().enumerate().filter(|(_, h)| h.level == 2) {
            let next = &md.heads[pos + 1..];
            let end = next
                .iter()
                .find(|h| h.level <= 2)
                .map_or(md.lines.len(), |h| h.at);
            let mut section = Section {
                title: head.title.clone(),
                lines: head.at..end,
                ..Default::default()
            };
            match result.kind {
                Some(Kind::Research) if head.title.eq_ignore_ascii_case("Open questions") => {
                    section.total = md
                        .bullets
                        .iter()
                        .filter(|b| section.lines.contains(&b.start))
                        .count();
                }
                Some(Kind::Plan) => md.progress(&mut section, next),
                Some(Kind::Spec) if head.title.eq_ignore_ascii_case("Open questions") => {
                    md.questions(next, end, None, &mut result.items)
                }
                Some(Kind::Spec) if head.title.eq_ignore_ascii_case("Decisions") => {
                    let mut start = head.at;
                    for sub in next
                        .iter()
                        .take_while(|h| h.at < end)
                        .filter(|h| h.level == 3)
                    {
                        md.decision(start, sub.at, head, &mut result.decisions);
                        start = sub.at;
                    }
                    md.decision(start, end, head, &mut result.decisions);
                }
                Some(Kind::Audit)
                    if doc
                        .tells
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case(&head.title)) =>
                {
                    md.questions(next, end, Some(&doc.fields), &mut result.items)
                }
                _ => (),
            }
            result.sections.push(section);
        }
        if result.kind == Some(Kind::Todo) {
            md.todos(&mut result);
        }
        let mut counts = HashMap::new();
        if result.kind == Some(Kind::Audit) {
            // Findings outside a named section count too: an edit can bring one in under a shared ID.
            for head in md.heads.iter().filter(|h| h.level == 3) {
                if let Some(m) = ITEM.captures(&head.title) {
                    *counts.entry(m[1].to_owned()).or_insert(0) += 1;
                }
            }
        } else {
            for item in &result.items {
                *counts.entry(item.key.clone()).or_insert(0) += 1;
            }
        }
        if result.kind == Some(Kind::Todo) {
            let mut seen = HashMap::new();
            for item in &mut result.items {
                let n = seen.entry(item.key.clone()).or_insert(0);
                *n += 1;
                item.twin = counts[&item.key] > 1;
                item.key = format!("{}\0{n}/{}", item.key, counts[&item.key]);
            }
        } else if result.kind == Some(Kind::Audit) {
            // A repeat is known by its section and wording, so no draft moves to the other finding.
            let wording = |item: &Item| {
                let at = item.lines.start;
                let section = result.sections.iter().find(|s| s.lines.contains(&at));
                let text = doc.text[md.starts[at]..item.write.start].trim();
                format!("{}\0{text}", section.map_or("", |s| &s.title))
            };
            let mut twins = HashMap::new();
            for item in &result.items {
                *twins.entry(wording(item)).or_insert(0) += 1;
            }
            let mut seen = HashMap::new();
            for item in &mut result.items {
                let count = counts[&item.id];
                if count > 1 {
                    let wording = wording(item);
                    item.twin = twins[&wording] > 1;
                    let n = seen.entry(wording.clone()).or_insert(0);
                    *n += 1;
                    item.key = format!("{wording}\0{n}/{}/{count}", twins[&wording]);
                }
            }
        } else {
            result.items.retain(|i| counts[&i.key] == 1);
        }
        if result.kind == Some(Kind::Audit) {
            result.list_lines = result.items.iter().map(|item| item.lines.start).collect();
            let rank = |item: &Item, name| match item
                .field(name)
                .map(|f| f.value.to_ascii_lowercase())
                .as_deref()
            {
                Some("high") => 0,
                Some("medium") => 1,
                Some("low") => 2,
                _ => 3,
            };
            let sections = &result.sections;
            let place = |item: &Item| {
                let title = &sections
                    .iter()
                    .find(|s| s.lines.contains(&item.lines.start))
                    .unwrap()
                    .title
                    .to_lowercase();
                sections
                    .iter()
                    .position(|s| s.title.to_lowercase() == *title)
                    .unwrap()
            };
            for item in &mut result.items {
                item.impact = ["High impact", "Medium impact", "Low impact"]
                    .get(rank(item, "Impact"))
                    .copied();
                item.group = if doc.by_section {
                    sections[place(item)].title.clone()
                } else {
                    item.impact.unwrap_or("Unrated").into()
                };
            }
            result.items.sort_by_cached_key(|item| {
                (
                    if doc.by_section { place(item) } else { 0 },
                    rank(item, "Impact"),
                    rank(item, "Confidence"),
                )
            });
        }
        if matches!(result.kind, Some(Kind::Plan | Kind::Spec)) {
            if result.kind == Some(Kind::Spec)
                && let Some(s) = result.sections.first()
                && s.title.eq_ignore_ascii_case("End state")
            {
                result.introduction = Some(s.lines.clone());
            }
            result
                .screens
                .extend((0..result.items.len()).map(Screen::Question));
            result
                .screens
                .extend((0..result.decisions.len()).map(Screen::Decision));
            for phase in [true, false] {
                for (i, s) in result.sections.iter().enumerate() {
                    if result.introduction.as_ref() == Some(&s.lines)
                        || s.phase.is_some() != phase
                        || result.kind == Some(Kind::Spec)
                            && (result
                                .items
                                .iter()
                                .any(|q| s.lines.contains(&q.lines.start))
                                || result
                                    .decisions
                                    .iter()
                                    .any(|d| s.lines.contains(&d.lines.start)))
                    {
                        continue;
                    }
                    result.screens.push(Screen::Section(i));
                }
            }
            result.list_lines = result
                .screens
                .iter()
                .map(|&page| result.range(page).start)
                .collect();
            result.list_lines.sort_unstable();
        }
        result
    }
    pub(crate) fn same_screen(&self, old: Screen, next: &Self, new: Screen) -> bool {
        match (old, new) {
            (Screen::Question(i), Screen::Question(j)) => {
                self.items[i].key == next.items[j].key && self.items[i].title == next.items[j].title
            }
            (Screen::Decision(i), Screen::Decision(j)) => {
                self.decisions[i].title == next.decisions[j].title
                    && self.decisions[i].key == next.decisions[j].key
            }
            (Screen::Section(i), Screen::Section(j)) => {
                let t = &self.sections[i].title;
                next.sections[j].title == *t
                    && self.sections[..i].iter().filter(|s| s.title == *t).count()
                        == next.sections[..j].iter().filter(|s| s.title == *t).count()
            }
            _ => false,
        }
    }
    pub fn range(&self, screen: Screen) -> &Range<usize> {
        match screen {
            Screen::Section(i) => &self.sections[i].lines,
            Screen::Decision(i) => &self.decisions[i].lines,
            Screen::Question(i) => &self.items[i].lines,
        }
    }
    /// The title's line, or the first of a document without one.
    pub(crate) fn top(&self) -> usize {
        self.title_line.unwrap_or(0)
    }
    pub fn item(&self, key: &str) -> Option<&Item> {
        self.items.iter().find(|item| item.key == key)
    }
    pub(crate) fn group_target(&self, range: Range<usize>) -> (usize, Option<usize>) {
        let mut open = range.clone().filter(|&n| !self.items[n].answered());
        let next = open.next();
        (
            usize::from(next.is_some()) + open.count(),
            next.or_else(|| range.into_iter().next()),
        )
    }
    pub(crate) fn group_range(&self, n: usize) -> Range<usize> {
        let group = &self.items[n].group;
        let start = self.items.iter().position(|i| i.group == *group).unwrap();
        let size = self.items[start..]
            .iter()
            .take_while(|i| i.group == *group)
            .count();
        start..start + size
    }
    pub fn can_send(&self) -> bool {
        match self.kind {
            Some(Kind::Audit) => self.items.iter().any(|item| item.saved.choice == "accept"),
            Some(Kind::Spec) => self.items.iter().any(Item::answered),
            Some(Kind::Todo) => !self.items.is_empty(),
            _ => false,
        }
    }
}

impl Markdown<'_> {
    fn line(&self, byte: usize) -> usize {
        self.starts.partition_point(|&s| s <= byte) - 1
    }
    fn end(&self, i: usize) -> usize {
        self.starts[i] + self.lines[i].len()
    }
    fn decision(&self, start: usize, end: usize, head: &Heading, out: &mut Vec<Decision>) {
        if start == head.at
            && self.lines[start + 1..end]
                .iter()
                .all(|l| l.trim().is_empty())
        {
            return;
        }
        let title = &self.heads.iter().find(|h| h.at == start).unwrap().title;
        let (key, title) = ITEM
            .captures(title)
            .filter(|m| m[1].starts_with('Q'))
            .map_or_else(
                || {
                    (
                        String::new(),
                        if start == head.at {
                            "Other decisions".into()
                        } else {
                            title.clone()
                        },
                    )
                },
                |m| (m[1].to_owned(), m[2].to_owned()),
            );
        let chosen = (start + 1..end)
            .find(|i| !self.literal.contains(i) && self.lines[*i].starts_with("Chosen:"));
        out.push(Decision {
            title,
            key,
            lines: start..end,
            chosen,
        });
    }
    fn progress(&self, section: &mut Section, heads: &[Heading]) {
        let Some(m) = PHASE.captures(&section.title) else {
            return;
        };
        section.phase = Some(m[1].to_owned());
        section.files = self
            .tables
            .iter()
            .filter(|t| {
                if !section.lines.contains(&t.start) || t.len() < 3 {
                    return false;
                }
                let mut cells = self.lines[t.start]
                    .trim()
                    .trim_matches('|')
                    .split('|')
                    .map(str::trim);
                cells.next().is_some_and(|s| {
                    matches!(s.to_ascii_lowercase().as_str(), "file" | "files" | "path")
                }) && cells.next().is_some()
                    && cells.next().is_none()
            })
            .cloned()
            .collect();
        let Some((i, verify)) = heads
            .iter()
            .enumerate()
            .take_while(|(_, h)| h.at < section.lines.end)
            .find(|(_, h)| h.level == 3 && h.title.eq_ignore_ascii_case("Verify"))
        else {
            return;
        };
        section.verify = Some(verify.at);
        let end = heads[i + 1..]
            .iter()
            .find(|h| h.level <= 3)
            .map_or(section.lines.end, |h| h.at);
        for b in self
            .bullets
            .iter()
            .filter(|b| (verify.at..end).contains(&b.start))
        {
            if let Some(m) = BOX.captures(self.lines[b.start]) {
                section.total += 1;
                section.met += usize::from(m[2].eq_ignore_ascii_case("x"));
            }
        }
    }
    /// Reads findings when given an audit's custom field names, and questions when given none.
    fn questions(
        &self,
        heads: &[Heading],
        end: usize,
        custom: Option<&[String]>,
        out: &mut Vec<Item>,
    ) {
        let audit = custom.is_some();
        for (i, h) in heads
            .iter()
            .enumerate()
            .take_while(|(_, h)| h.at < end)
            .filter(|(_, h)| h.level == 3)
        {
            let Some(m) = ITEM.captures(&h.title) else {
                continue;
            };
            if !m[1].starts_with(if audit { 'F' } else { 'Q' }) {
                continue;
            }
            let until = heads[i + 1..]
                .iter()
                .find(|h| h.level <= 3)
                .map_or(end, |h| h.at);
            let last = (h.at..until)
                .rev()
                .find(|&at| !self.lines[at].trim().is_empty())
                .unwrap();
            let found = (h.at + 1..=last)
                .filter(|at| !self.literal.contains(at))
                .find_map(|at| {
                    let s = self.lines[at];
                    let first = if audit {
                        s.strip_prefix("Triage:")?
                    } else {
                        ANSWER.captures(s)?.get(1)?.as_str()
                    };
                    Some((at, first.trim()))
                });
            let mut item = Item {
                key: m[1].to_owned(),
                id: m[1].to_owned(),
                impact: None,
                pull: None,
                title: m[2].to_owned(),
                lines: h.at..last + 1,
                order: vec![],
                options: vec![],
                option_text: vec![],
                fields: vec![],
                group: String::new(),
                answer_line: found.map(|f| f.0),
                saved: Answer::default(),
                write: self.end(last)..self.end(last),
                label: if audit { "Triage" } else { "Answer" },
                source: self.lines[h.at..found.map_or(last + 1, |f| f.0)]
                    .join("\n")
                    .trim_end()
                    .into(),
                twin: false,
            };
            if let Some(custom) = custom {
                let end = item.answer_line.unwrap_or(last + 1);
                for at in h.at + 1..end {
                    if !self.literal.contains(&at)
                        && let Some((name, value)) = self.lines[at].split_once(':')
                        && (matches!(
                            name,
                            "Tell"
                                | "Locations"
                                | "Evidence"
                                | "Verdict"
                                | "Proposed fix"
                                | "Behaviour risk"
                                | "Impact"
                                | "Confidence"
                                | "Source"
                        ) || custom.iter().any(|field| field == name))
                    {
                        item.fields.push(Field {
                            name: name.into(),
                            value: value.trim().into(),
                            lines: at..at + 1,
                        });
                    } else if let Some(field) = item.fields.last_mut() {
                        field.lines.end = at + 1;
                        field.value.push('\n');
                        field.value.push_str(self.lines[at]);
                    }
                }
                for field in &mut item.fields {
                    field.value.truncate(field.value.trim_end().len());
                }
                item.order = item.reading_order();
            } else {
                let mut next = h.at + 1;
                for b in &self.bullets {
                    if b.start >= next
                        && b.start < found.map_or(until, |f| f.0)
                        && let Some(letter) = OPTION.captures(self.lines[b.start])
                    {
                        item.options.push((b.start, letter[1].to_owned()));
                        let end = b.end.min(found.map_or(until, |f| f.0));
                        item.option_text
                            .push(self.lines[b.start..end].join("\n").trim().into());
                        next = b.end;
                    }
                }
            }
            if let Some((at, first)) = found {
                item.write = self.starts[at]..self.end(last);
                let rest = self.lines[at + 1..=last].join("\n");
                if item.accepts(first) {
                    item.saved.choice = first.into();
                    item.saved.note = rest.trim().into();
                } else {
                    item.saved.note = format!("{first}\n{rest}").trim().into();
                }
            }
            out.push(item)
        }
    }
    fn todos(&self, result: &mut Artifact) {
        for b in &self.bullets {
            let i = b.start;
            let Some(m) = BOX.captures(self.lines[i]) else {
                continue;
            };
            let choice = match &m[2] {
                "x" | "X" => "done",
                "-" => "skipped",
                " " => "open",
                _ => continue,
            };
            let rest = m[3].trim();
            let (title, note) = rest.rsplit_once(" — ").unwrap_or((rest, ""));
            let section = result
                .sections
                .iter()
                .find(|s| s.lines.contains(&i))
                .map_or("", |s| &s.title);
            let mut fields = Vec::new();
            let mut details = String::new();
            let mut child_end = i + 1;
            for at in i + 1..b.end {
                if at < child_end {
                    continue;
                }
                let line = self.lines[at];
                if !self.literal.contains(&at) {
                    if BOX.is_match(line)
                        && let Some(child) = self.bullets.iter().find(|child| child.start == at)
                    {
                        child_end = child.end;
                        continue;
                    }
                    if let Some((name, value)) = line
                        .trim()
                        .trim_start_matches(['-', '+', '*'])
                        .trim()
                        .split_once(": ")
                        && matches!(name, "Where" | "Run" | "Check")
                    {
                        fields.push(Field {
                            name: name.into(),
                            value: value.trim().into(),
                            lines: at..at + 1,
                        });
                    }
                }
                details.push_str(line);
                details.push('\n');
            }
            let details = details.trim();
            result.items.push(Item {
                key: format!("{section}\0{title}\0{details}"),
                id: String::new(),
                impact: None,
                title: title.into(),
                pull: PullRef::find(title).or_else(|| {
                    fields
                        .iter()
                        .filter(|f: &&Field| f.name == "Where")
                        .find_map(|f| PullRef::find(&f.value))
                }),
                lines: b.clone(),
                order: vec![],
                options: vec![],
                option_text: vec![],
                fields,
                group: section.into(),
                write: self.starts[i] + m.get(1).unwrap().start()..self.end(i),
                label: "Todo",
                source: String::new(),
                twin: false,
                answer_line: None,
                saved: Answer {
                    choice: choice.into(),
                    note: note.into(),
                },
            });
        }
    }
}

// Catches a link to the wrong repository.
#[test]
fn a_todo_finds_its_pull_request_but_not_a_bare_number() {
    let find = |title: &str, place: &str| {
        let doc = Document {
            format: "markdown".into(),
            kind: Some("TODO".into()),
            text: format!("- [ ] {title}\n  - Where: {place}\n  - Run: `open acme/run#5`\n"),
            ..Default::default()
        };
        let pull = Artifact::parse(&doc).items.remove(0).pull;
        pull.map(|p| format!("{} {}", p.repo, p.number))
    };
    for (title, place, expected) in [
        ("Merge acme/web#12", "GitHub", Some("acme/web 12")),
        (
            "Merge it",
            "acme/web.go#12, then acme/api#3",
            Some("acme/web.go 12"),
        ),
        ("Merge acme/web#12", "acme/api#3", Some("acme/web 12")),
        ("Merge #7, then acme/web#12", "", Some("acme/web 12")),
        (
            "Merge it",
            "https://github.com/acme/web/pull/12/files",
            Some("acme/web 12"),
        ),
        (
            "Merge it",
            "(github.com/acme/web/pull/12)",
            Some("acme/web 12"),
        ),
        ("Merge #12", "web#12", None),
        ("Merge it", "https://github.com/acme/web/issues/12", None),
        ("Merge it", "https://example.com/acme/web/pull/12", None),
        ("Merge it", "https://notgithub.com/acme/web/pull/12", None),
        ("Merge it", "https://example.com/team/acme/web#12", None),
        ("Merge it", "group/acme/web#12", None),
        ("Merge it", "acme/..#12", None),
        ("Merge it", "acme/web#12abc", None),
        ("Merge it", "acme/web#99999999999", None),
    ] {
        assert_eq!(find(title, place).as_deref(), expected, "{title}, {place}");
    }
}
