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
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub choice: String,
    pub note: String,
}

#[derive(Debug)]
pub struct Item {
    pub key: String,
    pub title: String,
    pub lines: Range<usize>,
    pub options: Vec<(usize, String)>,
    pub saved: Answer,
    pub answer_line: Option<usize>,
    write: Range<usize>,
    label: &'static str,
}

impl Item {
    pub fn answered(&self) -> bool {
        !self.saved.choice.is_empty() || !self.saved.note.is_empty()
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
                next.push_str(
                    &note
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                        .replace(" — ", " – "),
                );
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

#[derive(Default, Debug)]
pub struct Artifact {
    pub kind: Option<Kind>,
    pub sections: Vec<Section>,
    pub items: Vec<Item>,
    pub diagrams: Vec<Range<usize>>,
    pub metadata: Range<usize>,
    pub code: Vec<Range<usize>>,
    pub inline_code: Vec<Range<usize>>,
}

#[derive(Default)]
struct Heading {
    level: u8,
    at: usize,
    title: String,
}

struct Markdown<'a> {
    text: &'a str,
    lines: Vec<&'a str>,
    starts: Vec<usize>,
    heads: Vec<Heading>,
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
            text: &doc.text,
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
                    if doc.text.as_bytes().get(span.start) == Some(&b'`') {
                        result.inline_code.push(span);
                    }
                }
                _ => (),
            }
        }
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
                Some(Kind::Plan) => md.progress(&mut section, next),
                Some(Kind::Spec) if head.title.eq_ignore_ascii_case("Open questions") => {
                    md.questions(next, end, false, &mut result.items)
                }
                Some(Kind::Audit)
                    if doc
                        .tells
                        .iter()
                        .any(|name| name.eq_ignore_ascii_case(&head.title)) =>
                {
                    md.questions(next, end, true, &mut result.items)
                }
                _ => (),
            }
            result.sections.push(section);
        }
        if result.kind == Some(Kind::Todo) {
            md.todos(&mut result);
        }
        let mut counts = HashMap::new();
        for item in &result.items {
            *counts.entry(item.key.clone()).or_insert(0) += 1;
        }
        if result.kind == Some(Kind::Todo) {
            let mut seen = HashMap::new();
            for item in &mut result.items {
                let n = seen.entry(item.key.clone()).or_insert(0);
                *n += 1;
                item.key = format!("{}\0{n}/{}", item.key, counts[&item.key]);
            }
        } else {
            result.items.retain(|i| counts[&i.key] == 1);
        }
        result
    }
    pub fn item(&self, key: &str) -> Option<&Item> {
        self.items.iter().find(|item| item.key == key)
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
    fn progress(&self, section: &mut Section, heads: &[Heading]) {
        let Some(m) = PHASE.captures(&section.title) else {
            return;
        };
        section.phase = Some(m[1].to_owned());
        let Some((i, verify)) = heads
            .iter()
            .enumerate()
            .take_while(|(_, h)| h.at < section.lines.end)
            .find(|(_, h)| h.level == 3 && h.title.eq_ignore_ascii_case("Verify"))
        else {
            return;
        };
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
    fn questions(&self, heads: &[Heading], end: usize, audit: bool, out: &mut Vec<Item>) {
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
                title: m[2].to_owned(),
                lines: h.at..last + 1,
                options: vec![],
                answer_line: found.map(|f| f.0),
                saved: Answer::default(),
                write: self.end(last)..self.end(last),
                label: if audit { "Triage" } else { "Answer" },
            };
            if !audit {
                let mut next = h.at + 1;
                for b in &self.bullets {
                    if b.start >= next
                        && b.start < found.map_or(until, |f| f.0)
                        && let Some(letter) = OPTION.captures(self.lines[b.start])
                    {
                        item.options.push((b.start, letter[1].to_owned()));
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
            let details = self.text[self.end(i)..self.end(b.end - 1)].trim();
            result.items.push(Item {
                key: format!("{section}\0{title}\0{details}"),
                title: title.into(),
                lines: b.clone(),
                options: vec![],
                write: self.starts[i] + m.get(1).unwrap().start()..self.end(i),
                label: "Todo",
                answer_line: None,
                saved: Answer {
                    choice: choice.into(),
                    note: note.into(),
                },
            });
        }
    }
}
