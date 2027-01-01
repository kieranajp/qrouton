use std::{ops::Range, sync::LazyLock};
use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

const MOST_LINES: usize = 2000;
/// The longest file that is coloured.
pub(crate) const MOST_FILE_LINES: usize = 10_000;
const LONGEST_LINE: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Token {
    Comment,
    Keyword,
    String,
    Constant,
    Type,
}

/// The coloured byte ranges of each line, without its line ending.
pub(crate) type Lines = Vec<Vec<(Range<usize>, Token)>>;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

enum Rule {
    Ink(Token),
    Plain,
    /// Takes the ink of whatever it is inside.
    Outer,
}

/// The first rule that fits a scope wins.
static RULES: LazyLock<Vec<(Scope, Rule)>> = LazyLock::new(|| {
    use Rule::*;
    use Token::*;
    [
        ("source", Plain),
        ("text", Plain),
        ("meta.interpolation", Plain),
        ("meta.template.expression", Plain),
        ("comment", Ink(Comment)),
        ("string", Ink(String)),
        ("constant.character", Outer),
        ("constant.other.placeholder", Outer),
        ("constant", Ink(Constant)),
        ("keyword.operator", Plain),
        ("keyword", Ink(Keyword)),
        ("storage.type.function.arrow", Plain),
        ("storage.type.primitive", Ink(Type)),
        ("storage.type.go", Ink(Type)),
        ("storage.type.rust", Ink(Type)),
        ("storage.type.c", Ink(Type)),
        ("storage.type.sql", Ink(Type)),
        ("storage.type.php", Ink(Type)),
        ("storage.type.proto", Ink(Type)),
        ("storage", Ink(Keyword)),
        ("entity.name.type", Ink(Type)),
        ("entity.name.class", Ink(Type)),
        ("entity.name.struct", Ink(Type)),
        ("entity.name.enum", Ink(Type)),
        ("entity.name.interface", Ink(Type)),
        ("entity.name.trait", Ink(Type)),
        ("entity.name.tag", Ink(Type)),
        ("entity.other.inherited-class", Ink(Type)),
        ("support.type", Ink(Type)),
        ("support.class", Ink(Type)),
    ]
    .into_iter()
    .map(|(scope, rule)| (Scope::new(scope).expect("a short scope"), rule))
    .collect()
});

fn token(stack: &ScopeStack) -> Option<Token> {
    for scope in stack.as_slice().iter().rev() {
        match RULES.iter().find(|(rule, _)| rule.is_prefix_of(*scope)) {
            Some((_, Rule::Ink(token))) => return Some(*token),
            Some((_, Rule::Plain)) => return None,
            Some((_, Rule::Outer)) | None => (),
        }
    }
    None
}

/// What says how to read some code.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Code {
    /// What a code block calls its language.
    Block(String),
    /// The name of a file, without its folder.
    File(String),
}

impl Code {
    fn most_lines(&self) -> usize {
        match self {
            Self::Block(_) => MOST_LINES,
            Self::File(_) => MOST_FILE_LINES,
        }
    }

    fn syntax(&self) -> Option<&'static SyntaxReference> {
        let find = |name| SYNTAXES.find_syntax_by_token(known(name));
        match self {
            // D2 is drawn as a diagram.
            Self::Block(language) if language.is_empty() || language.eq_ignore_ascii_case("d2") => {
                None
            }
            Self::Block(language) => find(language),
            Self::File(name) => find(name)
                .or_else(|| find(name.rsplit_once('.')?.1))
                .filter(|syntax| syntax.name != "Plain Text"),
        }
    }
}

/// Splits code into tokens, or returns nothing for code that stays in one colour.
/// It is slow, so call it away from the main thread.
pub(crate) fn read(code: &Code, text: &str) -> Option<Lines> {
    if text.lines().count() > code.most_lines()
        || text.lines().any(|line| line.chars().count() > LONGEST_LINE)
    {
        return None;
    }
    let syntax = code.syntax()?;
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    text.lines()
        .map(|line| {
            let mut found: Vec<(Range<usize>, Token)> = Vec::new();
            let mut add = |range: Range<usize>, token: Option<Token>| {
                let Some(token) = token.filter(|_| !range.is_empty()) else {
                    return;
                };
                match found.last_mut() {
                    Some((last, same)) if last.end == range.start && *same == token => {
                        last.end = range.end
                    }
                    _ => found.push((range, token)),
                }
            };
            let mut at = 0;
            for (to, op) in state.parse_line(&format!("{line}\n"), &SYNTAXES).ok()? {
                let to = to.min(line.len());
                // Rust's definition gives `let` the scope of a type.
                let ink = match token(&stack) {
                    Some(Token::Type) if &line[at..to] == "let" => Some(Token::Keyword),
                    ink => ink,
                };
                add(at..to, ink);
                stack.apply(&op).ok()?;
                at = to;
            }
            add(at..line.len(), token(&stack));
            Some(found)
        })
        .collect()
}

/// The usual names that the definitions leave out.
fn known(language: &str) -> &str {
    match language.to_ascii_lowercase().as_str() {
        "shell" | "shellscript" => "sh",
        "golang" => "go",
        "jsonc" | "json5" => "json",
        "docker" => "dockerfile",
        "jsx" => "tsx",
        "python3" => "py",
        _ => language,
    }
}

#[cfg(test)]
pub(crate) fn block(language: &str, text: &str) -> Option<Lines> {
    read(&Code::Block(language.into()), text)
}

// A file that isn't recognised stays in one colour, and so does a huge one.
#[test]
fn files_are_known_by_their_whole_name_then_their_extension() {
    let file = |name: &str, text: &str| read(&Code::File(name.into()), text);
    for (name, text) in [
        ("main.rs", "let a = 1; // b"),
        ("Makefile", "# a"),
        ("go.mod", "module a // b"),
        ("CMakeLists.txt", "# a"),
        ("Cargo.lock", "# a"),
        ("Dockerfile", "# a"),
        ("page.jsx", "// a"),
    ] {
        let lines = file(name, text).unwrap_or_else(|| panic!("{name} is not known"));
        let comment = lines[0].iter().any(|(_, token)| *token == Token::Comment);
        assert!(comment, "{name} {lines:?}");
    }
    for name in ["notes.txt", "LICENSE", "", "a.unheard-of"] {
        assert_eq!(file(name, "let a = 1;"), None, "{name}");
    }
    let line = "let a = 1;\n";
    assert!(file("main.rs", &line.repeat(MOST_LINES + 1)).is_some());
    assert_eq!(file("main.rs", &line.repeat(MOST_FILE_LINES + 1)), None);
}

// Reading these would hold up the colours of the whole page, or fail.
#[test]
fn unknown_huge_and_minified_blocks_stay_plain() {
    let line = "let a = 1;\n";
    assert!(block("rs", line).is_some());
    for (language, text) in [
        ("", line.into()),
        ("wat", line.into()),
        ("d2", line.into()),
        ("D2", line.into()),
        ("rs", line.repeat(MOST_LINES + 1)),
        ("rs", format!("{line}{}", "a".repeat(LONGEST_LINE + 1))),
    ] {
        assert_eq!(block(language, &text), None, "{language} {}", text.len());
    }
}

// Drawing a range that splits a character panics.
#[test]
fn ranges_fall_on_character_boundaries_in_unicode_code() {
    let text = "// é 中\r\nlet β = \"Å🦀\"; // e\u{301}\r\n\r\nfn ü() -> u32 { 42 }";
    let lines = block("rs", text).unwrap();
    assert_eq!(lines.len(), text.lines().count());
    let found: Vec<_> = text
        .lines()
        .zip(&lines)
        .flat_map(|(line, found)| {
            found
                .iter()
                .map(|(range, token)| (&line[range.clone()], *token))
        })
        .collect();
    for want in [
        ("// é 中", Token::Comment),
        ("let", Token::Keyword),
        ("\"Å🦀\"", Token::String),
        ("// e\u{301}", Token::Comment),
        ("u32", Token::Type),
        ("42", Token::Constant),
    ] {
        assert!(found.contains(&want), "{want:?} {found:?}");
    }
}

// A new version of the definitions can rename the scopes that the rules look for.
#[test]
fn common_languages_and_their_other_names_are_read() {
    for (language, text, want) in [
        ("shell", "for n in 1; do", Token::Keyword),
        ("golang", "func a(b Money) {}", Token::Type),
        ("ts", "const a = 1", Token::Keyword),
        ("jsx", "const a = null", Token::Constant),
        ("jsonc", "{\"a\": true}", Token::Constant),
        ("docker", "FROM scratch", Token::Keyword),
        ("python3", "def a(): pass", Token::Keyword),
        ("sql", "SELECT 1", Token::Keyword),
        ("yaml", "a: b # c", Token::Type),
        ("tf", "a = \"b\"", Token::String),
        ("html", "<p>a</p>", Token::Type),
        ("php", "<?php return null;", Token::Constant),
    ] {
        let lines = block(language, text).unwrap();
        assert!(
            lines[0].iter().any(|(_, token)| *token == want),
            "{language}"
        );
    }
}
