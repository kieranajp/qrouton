use super::*;

pub(super) struct File {
    pub start: usize,
    pub path: String,
    change: &'static str,
    binary: bool,
    plus: usize,
    minus: usize,
}

pub(super) fn files(text: &str, lines: &[Line]) -> Vec<File> {
    let mut files = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let value = &text[line.span.clone()];
        if line.style == Style::File {
            let Some((_, path)) = value
                .strip_prefix("diff --git a/")
                .and_then(|p| p.split_once(" b/"))
                .filter(|(old, new)| !old.is_empty() && !new.is_empty())
            else {
                return Vec::new();
            };
            files.push(File {
                start: i,
                path: path.to_owned(),
                change: "Modified",
                binary: false,
                plus: 0,
                minus: 0,
            });
        } else if let Some(file) = files.last_mut() {
            match line.style {
                Style::Added => file.plus += 1,
                Style::Removed => file.minus += 1,
                _ if value.starts_with("new file mode ") || value == "--- /dev/null" => {
                    file.change = "Added"
                }
                _ if value.starts_with("deleted file mode ") || value == "+++ /dev/null" => {
                    file.change = "Deleted"
                }
                _ if value.starts_with("rename from ") => file.change = "Renamed",
                _ if value.starts_with("Binary files ") || value == "GIT binary patch" => {
                    file.binary = true
                }
                _ => {}
            }
        }
    }
    files
}

/// What a patch of every repository says it covers, from the header above each one.
pub(super) fn covered(text: &str) -> Option<String> {
    let mut names = text.lines().filter_map(|line| {
        let folder = line.strip_prefix("=== ")?.strip_suffix("/ ===")?;
        folder.rsplit('/').next()
    });
    let first = names.next()?;
    match names.count() {
        0 => Some(first.to_owned()),
        more => Some(format!("{} repositories", more + 1)),
    }
}

/// The repository in the label of a tab that shows one.
fn named(label: &str) -> Option<&str> {
    label.strip_prefix("diff:").filter(|name| !name.is_empty())
}

impl Source {
    pub(super) fn file(&self, i: usize) -> Option<&File> {
        let end = self.files.partition_point(|f| f.start <= i);
        self.files[..end].last()
    }
}

impl Reader {
    pub(super) fn show_file(&mut self, line: usize) {
        if let Some(file) = self.source.file(line) {
            self.collapsed.remove(&file.start);
        }
    }
}

#[derive(Clone, PartialEq)]
pub(crate) enum Patch {
    Raw(bool),
    Toggle(usize),
    All(bool),
}
impl Workspace {
    /// Whether a document is a patch that can be folded by file.
    pub fn foldable(&self, id: &str) -> bool {
        self.readers.get(id).is_some_and(|r| {
            let source = &r.source;
            source.doc.format == "diff" && !source.files.is_empty() && source.doc.line == 0
        })
    }
    pub fn patch(&mut self, id: &str, op: Patch) {
        let Some(reader) = self.readers.get_mut(id) else {
            return;
        };
        match op {
            Patch::Raw(raw) => reader.raw = raw,
            Patch::All(collapse) => {
                reader.collapsed.clear();
                if collapse {
                    reader
                        .collapsed
                        .extend(reader.source.files.iter().map(|f| f.start));
                }
                reader.reveal(0);
            }
            Patch::Toggle(start) => {
                if !reader.collapsed.remove(&start) {
                    reader.collapsed.insert(start);
                }
            }
        }
        reader.scroll.remeasure();
    }
}

pub(super) fn patch_pad(compact: bool) -> f32 {
    if compact { 8. } else { 14. }
}

fn counts(plus: usize, minus: usize) -> Div {
    row()
        .gap(units(GAP))
        .child(div().text_color(rgb(GREEN)).child(format!("+{plus}")))
        .child(div().text_color(rgb(RED)).child(format!("−{minus}")))
}

pub(super) fn overview(reader: &Reader, label: &str, compact: bool) -> Div {
    let source = &reader.source;
    let n = source.files.len();
    let count = if n == 1 {
        "1 file".into()
    } else {
        format!("{n} files")
    };
    let repository = named(label)
        .map(str::to_owned)
        .or_else(|| source.covered.clone());
    column()
        .flex_none()
        .px(units(if compact { 12. } else { READING_MARGIN }))
        .pb(units(18.))
        .child(secondary().child("Change overview"))
        .child(heading(READER_TITLE).child(count))
        .child(
            row()
                .flex_wrap()
                .children(repository.map(|name| {
                    secondary()
                        .debug_selector(|| "diff-repository".into())
                        .child(name)
                }))
                .child(counts(source.additions, source.deletions)),
        )
}

impl DocumentPane {
    pub(super) fn file_header(
        &self,
        path: gpui::AnyElement,
        id: &str,
        file: &File,
        compact: bool,
    ) -> gpui::AnyElement {
        let r = &self.workspace.readers[id];
        let collapsed = r.collapsed.contains(&file.start);
        let label = format!(
            "{} {}",
            if collapsed { "Expand" } else { "Collapse" },
            file.path
        );
        let control = Control::disclosure(format!("file-{}", file.start), label, "", !collapsed);
        let first = r
            .source
            .files
            .first()
            .is_some_and(|f| f.start == file.start);
        let line = DIFF
            .apply(mono(row()))
            .w_full()
            .px(units(patch_pad(compact)))
            .py(units(8.))
            .bg(rgb(WELL))
            .child(self.bind(
                control,
                Intent::Patch(
                    id.into(),
                    r.source.doc.hash.clone(),
                    Patch::Toggle(file.start),
                ),
            ))
            .child(path)
            .child(
                row()
                    .flex_none()
                    .debug_selector(|| format!("file-facts-{}", file.start))
                    .text_color(rgb(DIM))
                    .child(file.change)
                    .when(file.binary, |d| d.child("Binary"))
                    .child(counts(file.plus, file.minus)),
            );
        column()
            .w_full()
            .when(!first, |d| d.pt(units(10.)))
            .child(line)
            .into_any_element()
    }
    pub(super) fn patch_footer(&self, id: &str, compact: bool) -> Div {
        let r = &self.workspace.readers[id];
        let action = |op| Intent::Patch(id.into(), r.source.doc.hash.clone(), op);
        let size = if compact {
            ui::KeySize::Small
        } else {
            ui::KeySize::Standard
        };
        let mut keys = row().gap(units(KEY_GAP)).flex_wrap();
        if !r.raw {
            for (name, label, collapse) in [
                ("expand-files", "Expand all", false),
                ("collapse-files", "Collapse all", true),
            ] {
                keys = keys.child(self.bind(
                    Control::button(name, label, Button::Neutral).size(size),
                    action(Patch::All(collapse)),
                ));
            }
        }
        let keys = keys.child(div().flex_1()).child(ui::segmented(
            "Files",
            "Raw patch",
            r.raw,
            |control, raw| self.bind(control, action(Patch::Raw(raw))),
        ));
        footer::footer(compact, Vec::new(), keys)
    }
}

#[test]
fn per_file_counts_ignore_headers_and_distinguish_renames_from_binary_additions() {
    let source = Source::new(Arc::new(Document {
        format: "diff".into(),
        text: concat!(
            "diff --git a/a b/a\nnew file mode 100644\n--- /dev/null\n+++ b/a\n@@ -0,0 +1 @@\n+added\n",
            "diff --git a/b b/b\ndeleted file mode 100644\n--- a/b\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n",
            "diff --git a/c b/d\nrename from c\nrename to d\n",
            "diff --git a/e b/e\nnew file mode 100644\nBinary files /dev/null and b/e differ"
        ).into(),
        ..Default::default()
    }));
    assert_eq!(
        source
            .files
            .iter()
            .map(|f| (f.path.as_str(), f.change, f.binary, f.plus, f.minus))
            .collect::<Vec<_>>(),
        [
            ("a", "Added", false, 1, 0),
            ("b", "Deleted", false, 0, 1),
            ("d", "Renamed", false, 0, 0),
            ("e", "Added", true, 0, 0)
        ]
    );
}

// Catches a diff that doesn’t say which repository it is from.
#[test]
fn a_diff_names_its_repository() {
    assert_eq!(named("diff:payments-api"), Some("payments-api"));
    assert_eq!(named("diff"), None);
    let header =
        |name: &str| format!("\n=== {name}/ ===\ndiff --git a/a b/a\n@@ -1 +1 @@\n+=== b/ ===\n");
    assert_eq!(covered(&header("src/web")).as_deref(), Some("web"));
    let three = ["src/web", "src/api", "kiosk"].map(header).concat();
    assert_eq!(covered(&three).as_deref(), Some("3 repositories"));
    assert_eq!(covered("diff --git a/a b/a\n"), None);
}
