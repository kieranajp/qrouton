use crate::strings;
use qrouton_rpc::v1::SessionRow;
use std::{cmp::Reverse, collections::HashMap, ops::Range};
use unicode_segmentation::UnicodeSegmentation;

pub struct SessionMatch {
    pub session: Option<usize>,
    pub(crate) name: Vec<Range<usize>>,
    pub(crate) detail: Option<(String, Vec<Range<usize>>)>,
    pub(super) rank: (Reverse<i64>, usize),
}

struct Field<'a> {
    text: &'a str,
    folded: Vec<char>,
    source: Vec<Range<usize>>,
    marks: Vec<Range<usize>>,
}

impl<'a> Field<'a> {
    fn new(text: &'a str, searching: bool) -> Self {
        let mut folded = Vec::new();
        let mut source = Vec::new();
        if searching {
            for (start, cluster) in text.grapheme_indices(true) {
                for c in cluster.chars().flat_map(char::to_lowercase) {
                    folded.push(c);
                    source.push(start..start + cluster.len());
                }
            }
        }
        Self {
            text,
            folded,
            source,
            marks: Vec::new(),
        }
    }

    fn hit(&self, word: &[char]) -> Option<(i64, Vec<usize>)> {
        let value = &self.folded;
        if let Some(at) = value.windows(word.len()).position(|run| run == word) {
            let score = if value.len() == word.len() {
                4000
            } else if at == 0 {
                3000
            } else {
                2000
            };
            return Some((score, (at..at + word.len()).collect()));
        }
        if value.len() < word.len() {
            return None;
        }
        let mut next = 0;
        let mut bonus = 0;
        let mut hits = Vec::new();
        for ch in word {
            let gap = value[next..].iter().position(|c| c == ch)?;
            let index = next + gap;
            if gap == 0 {
                bonus += 8;
            }
            if index == 0
                || value[index - 1].is_whitespace()
                || matches!(value[index - 1], '/' | '_' | '-')
            {
                bonus += 8;
            }
            bonus -= gap.min(8) as i64;
            hits.push(index);
            next = index + 1;
        }
        Some((1000 + bonus.clamp(-200, 200), hits))
    }

    fn append(&self, text: &mut String, ranges: &mut Vec<Range<usize>>) {
        let offset = text.len();
        text.push_str(self.text);
        ranges.extend(self.marks.iter().map(|r| r.start + offset..r.end + offset));
    }
}

fn ranked(
    session: Option<usize>,
    mut fields: Vec<Field>,
    words: &[Vec<char>],
    duplicate: bool,
) -> Option<SessionMatch> {
    let mut quality = 0;
    let mut priority = 0;
    for word in words {
        let (score, Reverse(index), hits) = fields
            .iter()
            .enumerate()
            .filter_map(|(i, f)| f.hit(word).map(|(score, hits)| (score, Reverse(i), hits)))
            .max_by_key(|(score, i, _)| (*score, *i))?;
        let field = &mut fields[index];
        quality += score;
        priority += index.min(2);
        field
            .marks
            .extend(hits.into_iter().map(|i| field.source[i].clone()));
    }
    for field in &mut fields {
        field.marks.sort_unstable_by_key(|r| r.start);
        field.marks.dedup();
    }
    let detail = session.and_then(|_| {
        let slug = &fields[1];
        let repos = &fields[2..];
        let show_slug = duplicate || !slug.marks.is_empty();
        if !show_slug && repos.iter().all(|repo| repo.marks.is_empty()) {
            return None;
        }
        let mut text = String::new();
        let mut ranges = Vec::new();
        for (i, repo) in repos.iter().enumerate() {
            if i == 0 || !repo.marks.is_empty() {
                if i > 0 {
                    text.push_str(", ");
                }
                repo.append(&mut text, &mut ranges);
            }
        }
        if repos.len() > 1 && repos[1..].iter().all(|r| r.marks.is_empty()) {
            text.push_str(&format!(" +{}", repos.len() - 1));
        }
        if show_slug {
            if !text.is_empty() {
                text.push_str("  ");
            }
            slug.append(&mut text, &mut ranges);
        }
        Some((text, ranges))
    });
    Some(SessionMatch {
        session,
        name: std::mem::take(&mut fields[0].marks),
        detail,
        rank: (Reverse(quality), priority),
    })
}

pub fn session_matches(query: &str, sessions: &[SessionRow]) -> Vec<SessionMatch> {
    let words: Vec<Vec<char>> = query
        .split_whitespace()
        .map(|w| w.chars().flat_map(char::to_lowercase).collect())
        .collect();
    let mut names = HashMap::new();
    for row in sessions {
        *names.entry(&row.name).or_insert(0) += 1;
    }
    let mut results = Vec::new();
    results.extend(ranked(
        None,
        vec![Field::new(strings::DASHBOARD, !words.is_empty())],
        &words,
        false,
    ));
    for (index, row) in sessions.iter().enumerate() {
        let fields = [&row.name, &row.slug]
            .into_iter()
            .chain(row.repos.iter().map(|r| &r.name))
            .map(|text| Field::new(text, !words.is_empty()))
            .collect();
        results.extend(ranked(Some(index), fields, &words, names[&row.name] > 1));
    }
    results.sort_by_key(|m| m.rank);
    results
}

#[cfg(test)]
mod tests {
    use super::*;
    use qrouton_rpc::v1::SessionRepo;

    fn row(name: &str, slug: &str, repos: &[&str]) -> SessionRow {
        SessionRow {
            name: name.into(),
            slug: slug.into(),
            repos: repos
                .iter()
                .map(|name| SessionRepo {
                    name: name.to_string(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn exact_prefix_substring_and_fuzzy_hits_break_ties_by_field_then_source_order() {
        let sessions = [
            row("reply via mail", "a", &[]),
            row("Hot fix", "b", &["pay"]),
            row("Repay", "c", &[]),
            row("Pay now", "d", &[]),
            row("Pay later", "e", &[]),
            row("Invoice", "pay", &[]),
            row("Pay", "f", &[]),
            row("p-a-y", "g", &[]),
        ];
        let slugs: Vec<_> = session_matches("PAY", &sessions)
            .iter()
            .map(|m| sessions[m.session.unwrap()].slug.as_str())
            .collect();
        assert_eq!(slugs, ["f", "pay", "b", "d", "e", "c", "g"]);
    }

    #[test]
    fn every_word_must_match_and_highlights_preserve_source_graphemes() {
        let rows = [
            row("İcé 💡", "first", &["one", "páy"]),
            row("İcé 💡", "second", &["one"]),
        ];
        let found = session_matches("ice 💡 páy", &rows);
        assert_eq!(found.len(), 1);
        let hit = &found[0];
        let marked: String = hit.name.iter().map(|r| &rows[0].name[r.clone()]).collect();
        assert_eq!(marked, "İcé💡");
        let (detail, marks) = hit.detail.as_ref().unwrap();
        assert!(detail.contains("first"));
        assert_eq!(
            marks.iter().map(|r| &detail[r.clone()]).collect::<String>(),
            "páy"
        );
    }
}
