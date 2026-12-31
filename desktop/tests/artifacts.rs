use qrouton_rpc::v1::Document;
use qrouton_window::{
    answers::Answers,
    artifacts::{Answer, Artifact},
};

fn doc(kind: &str, text: &str) -> Document {
    Document {
        format: "markdown".into(),
        kind: Some(kind.into()),
        text: text.into(),
        hash: "first".into(),
        tells: vec!["Evidence".into()],
        ..Default::default()
    }
}

#[test]
fn verify_counts_ignore_manual_observations_and_fenced_examples() {
    let cases: serde_json::Value = serde_json::from_str(include_str!(
        "../../internal/markdown/testdata/plan-phases.json"
    ))
    .unwrap();
    for case in cases.as_array().unwrap() {
        let parsed = Artifact::parse(&doc("PLAN", case["text"].as_str().unwrap()));
        let actual: Vec<_> = parsed
            .sections
            .iter()
            .filter_map(|s| {
                s.phase
                    .as_ref()
                    .map(|label| serde_json::json!([label, s.met, s.total]))
            })
            .collect();
        let expected: Vec<_> = case["phases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| serde_json::json!([p["label"], p["met"], p["total"]]))
            .collect();
        assert_eq!(actual, expected, "{}", case["name"]);
    }
}

#[test]
fn todo_edits_preserve_sibling_order_fields_and_code_and_detach_changed_twins() {
    let cases: serde_json::Value = serde_json::from_str(include_str!(
        "../../internal/markdown/testdata/todo-items.json"
    ))
    .unwrap();
    for case in cases.as_array().unwrap() {
        let document = doc("TODO", case["text"].as_str().unwrap());
        let parsed = Artifact::parse(&document);
        let expected = case["items"].as_array().unwrap();
        assert_eq!(parsed.items.len(), expected.len(), "{}", case["name"]);
        for (i, item) in parsed.items.iter().enumerate() {
            assert_eq!(item.title, expected[i]["text"]);
            assert_eq!(item.lines.start + 1, expected[i]["line"]);
            assert_eq!(item.saved.choice, expected[i]["state"]);
            assert_eq!(item.saved.note, expected[i]["note"]);
            assert_eq!(item.group, expected[i]["section"]);
            for name in ["Where", "Check", "Run"] {
                assert_eq!(
                    item.field(name).map_or("", |f| f.value.as_str()),
                    expected[i][name.to_lowercase()],
                    "{}",
                    case["name"]
                );
            }
            let value = Answer {
                choice: "skipped".into(),
                note: "New — note".into(),
            };
            let edited = item.replace(&document.text, &value).unwrap();
            let next = Artifact::parse(&doc("TODO", &edited));
            let changed = &next.items[i];
            assert_eq!(changed.saved.note, "New – note");
            assert_eq!(changed.saved.choice, "skipped");
            assert_eq!(
                changed
                    .replace(&edited, &item.saved)
                    .unwrap()
                    .replace("[X]", "[x]"),
                document.text.replace("[X]", "[x]")
            );
        }
    }
    let twins = Artifact::parse(&doc("TODO", "- [ ] Ship\n- [ ] Ship\n"));
    let one = Artifact::parse(&doc("TODO", "- [ ] Ship\n"));
    assert!(one.item(&twins.items[0].key).is_none());
}

const SPEC: &str = include_str!("../../internal/markdown/testdata/review-spec.md");

#[test]
fn free_text_that_looks_like_a_choice_round_trips_without_rewriting_other_blocks() {
    let d = doc("SPEC", SPEC);
    let a = Artifact::parse(&d);
    assert_eq!(a.items.len(), 2);
    let q = &a.items[0];
    assert_eq!(q.saved.choice, "A");
    assert_eq!(q.saved.note, "First line\nSecond line");
    let value = Answer {
        choice: String::new(),
        note: "B\nKeep this free form".into(),
    };
    let next = q.replace(SPEC, &value).unwrap();
    assert_eq!(
        next,
        SPEC.replace(
            "Answer (choose): A\nFirst line\nSecond line",
            "Answer:\nB\nKeep this free form"
        )
    );
    assert_eq!(Artifact::parse(&doc("SPEC", &next)).items[0].saved, value);
}

#[test]
fn audit_only_plans_accepted_findings_and_never_touches_unselected_tells() {
    let d = doc(
        "AUDIT",
        "## Evidence\n### F1 — Duplicate\nTriage: reject\n\n## Unselected\n### F2 — Other\nTriage: accept\n",
    );
    let a = Artifact::parse(&d);
    assert!(!a.can_send());
    let changed = a.items[0]
        .replace(
            &d.text,
            &Answer {
                choice: "accept".into(),
                note: "Share it".into(),
            },
        )
        .unwrap();
    assert_eq!(changed, d.text.replace("reject", "accept\nShare it"));
    assert!(Artifact::parse(&doc("AUDIT", &changed)).can_send());
}

#[test]
fn changed_instance_rewrite_and_removal_keep_drafts_until_explicit_resolution() {
    let mut edits = Answers::default();
    let mut d = doc("SPEC", SPEC);
    let a = Artifact::parse(&d);
    edits.edit(
        "daemon",
        &d,
        &a.items[0],
        Answer {
            choice: "B".into(),
            note: "Keep me".into(),
        },
    );
    assert!(edits.prepare("other", &d, &a).is_none());
    d.text = SPEC.replace("Key?", "Changed?");
    d.hash = "remote".into();
    let changed = Artifact::parse(&d);
    assert!(edits.prepare("daemon", &d, &changed).is_none());
    let missing = Artifact::parse(&doc("SPEC", "## Decisions\n"));
    assert!(edits.prepare("daemon", &d, &missing).is_none());
    assert_eq!(edits.drafts["Q1"].copy(), "B\nKeep me");
    edits.reapply("daemon", &d, &changed.items[0]);
    assert!(edits.prepare("daemon", &d, &changed).is_none());
    d.text = SPEC.replace("Untouched.", "Changed?");
    let changed = Artifact::parse(&d);
    edits.reapply("daemon", &d, &changed.items[0]);
    assert!(
        edits
            .prepare("daemon", &d, &changed)
            .unwrap()
            .contains("Changed?")
    );
    let text = edits
        .begin("daemon", &d.clone().into(), &changed, 0)
        .unwrap();
    edits.edit(
        "daemon",
        &d,
        &changed.items[0],
        Answer {
            choice: "A".into(),
            note: "Keep typing".into(),
        },
    );
    edits.acknowledge("mine".into());
    d.text = text;
    d.hash = "mine".into();
    assert!(edits.reconcile("daemon", Some(&d.clone().into()), 1));
    let changed = Artifact::parse(&d);
    assert!(
        edits
            .prepare("daemon", &d, &changed)
            .unwrap()
            .contains("Keep typing")
    );
}

#[test]
fn fenced_notes_round_trip_and_unclosed_fences_cannot_swallow_following_questions() {
    let d = doc("SPEC", SPEC);
    let a = Artifact::parse(&d);
    let mut answers = Answers::default();
    let note = "```md\nAnswer: Example\n```";
    answers.edit(
        "here",
        &d,
        &a.items[0],
        Answer {
            choice: String::new(),
            note: note.into(),
        },
    );
    let text = answers.prepare("here", &d, &a).unwrap();
    let updated = Artifact::parse(&doc("SPEC", &text));
    assert_eq!(updated.items[0].saved.note, note);
    assert_eq!(updated.items[1].key, "Q2");
    for invalid in ["```md\nmissing end", "one\n## Extra heading"] {
        answers.edit(
            "here",
            &d,
            &a.items[0],
            Answer {
                choice: String::new(),
                note: invalid.into(),
            },
        );
        assert!(answers.prepare("here", &d, &a).is_none());
        assert_eq!(answers.drafts["Q1"].copy(), invalid);
    }
}

#[test]
fn saving_a_child_preserves_the_parent_key_and_newer_uncommitted_note() {
    let mut d = doc("TODO", "## Now\n- [ ] Parent\n  - [ ] Child\n");
    let a = Artifact::parse(&d);
    let mut answers = Answers::default();
    answers.edit(
        "here",
        &d,
        &a.items[1],
        Answer {
            choice: "done".into(),
            note: String::new(),
        },
    );
    answers.commit(&a.items[1].key);
    let text = answers.begin("here", &d.clone().into(), &a, 0).unwrap();
    answers.edit(
        "here",
        &d,
        &a.items[0],
        Answer {
            choice: "open".into(),
            note: "Still typing".into(),
        },
    );
    answers.acknowledge("mine".into());
    d.hash = "mine".into();
    d.text = text;
    let next = Artifact::parse(&d);
    assert!(answers.reconcile("here", Some(&d.clone().into()), 1));
    assert_eq!(next.items[0].key, a.items[0].key);
    assert!(
        answers
            .prepare("here", &d, &next)
            .unwrap()
            .contains("Parent — Still typing")
    );
    assert!(answers.begin("here", &d.into(), &next, 1).is_none());
}

#[test]
fn ranked_audits_preserve_original_ids_ranges_and_crlf_edits_across_unrated_findings() {
    let source = "## Evidence
### F4 — Untagged
```md
Impact: high
Triage: accept
```
Triage: Note alone

### F2 — Second
Impact: low
Confidence: high
Triage: reject

### F8 — Third
Impact: high
Confidence: medium
Triage:

### F1 — First
Locations: engine.go:7, io.go:3
Proposed fix: Keep one.
Impact: HIGH
Confidence: high
Triage:

### F7 — Equal
Impact: high
Confidence: medium
Triage:
"
    .replace('\n', "\r\n");
    let d = doc("AUDIT", &source);
    let parsed = Artifact::parse(&d);
    assert_eq!(
        parsed
            .items
            .iter()
            .map(|i| i.key.as_str())
            .collect::<Vec<_>>(),
        ["F1", "F8", "F7", "F2", "F4"]
    );
    assert!(!parsed.items[4].answered());
    assert_eq!(parsed.items[4].group, "Unrated");
    let locations = parsed.items[0].field("Locations").unwrap();
    assert_eq!(
        source.lines().nth(locations.lines.start).unwrap(),
        "Locations: engine.go:7, io.go:3"
    );
    let mut edits = Answers::default();
    for key in ["F8", "F1"] {
        edits.edit(
            "daemon",
            &d,
            parsed.item(key).unwrap(),
            Answer {
                choice: "accept".into(),
                note: key.into(),
            },
        );
    }
    let text = edits.prepare("daemon", &d, &parsed).unwrap();
    assert_eq!(
        text,
        source
            .replacen("Triage:\r\n", "Triage: accept\r\nF8\r\n", 1)
            .replacen("Triage:\r\n", "Triage: accept\r\nF1\r\n", 1)
    );
}

#[test]
fn crlf_choice_replaces_once_and_cannot_reapply_to_a_rewritten_option_with_the_same_letter() {
    let mut d = doc("SPEC", &SPEC.replace('\n', "\r\n"));
    let a = Artifact::parse(&d);
    let mut edits = Answers::default();
    edits.edit(
        "daemon",
        &d,
        &a.items[0],
        Answer {
            choice: "B".into(),
            note: "New\nlines".into(),
        },
    );
    assert_eq!(
        edits.prepare("daemon", &d, &a).unwrap(),
        d.text.replace(
            "Answer (choose): A\r\nFirst line\r\nSecond line",
            "Answer: B\r\nNew\r\nlines"
        )
    );
    d.text = d.text.replace("B. Fresh", "B. Original");
    d.hash = "new".into();
    let changed = Artifact::parse(&d);
    edits.reapply("daemon", &d, &changed.items[0]);
    assert!(edits.prepare("daemon", &d, &changed).is_none());
    assert_eq!(edits.drafts["Q1"].copy(), "B\nNew\nlines");
}

#[test]
fn a_new_viewport_does_not_finish_a_save_and_a_later_revert_cannot_trigger_a_second_write() {
    let mut d = doc("SPEC", SPEC);
    let parsed = Artifact::parse(&d);
    let mut edits = Answers::default();
    edits.edit(
        "daemon",
        &d,
        &parsed.items[0],
        Answer {
            choice: "B".into(),
            note: "new".into(),
        },
    );
    edits.commit("Q1");
    edits
        .begin("daemon", &d.clone().into(), &parsed, 3)
        .unwrap();
    edits.acknowledge("mine".into());
    d.viewport_epoch += 1;
    let d = std::sync::Arc::new(d);
    assert!(!edits.reconcile("daemon", Some(&d), 3));
    assert!(edits.conflicts("daemon", &d, &parsed).is_none());
    assert!(!edits.reconcile("daemon", Some(&d), 4));
    assert_eq!(
        edits
            .conflicts("daemon", &d, &parsed)
            .unwrap()
            .1
            .answer
            .note,
        "new"
    );
    assert!(edits.begin("daemon", &d, &parsed, 4).is_none());
}

#[test]
fn plan_overview_keeps_suffixes_and_only_converts_phase_file_tables() {
    use qrouton_window::artifacts::Screen;
    let plan = doc(
        "PLAN",
        "## Decisions\nFile|Change\n---|---\nx|y\n## Phase 3b — Fix\nFile|Change\n---|---\nx|y\n\n### Verify\n- [x] Tested\n### See\n- [ ] Observed\n## Phase 4b — Finish\n### Verify\n\n## Blockers",
    );
    let a = Artifact::parse(&plan);
    assert_eq!(
        a.screens,
        [
            Screen::Section(1),
            Screen::Section(2),
            Screen::Section(0),
            Screen::Section(3)
        ]
    );
    assert_eq!(a.sections[1].phase.as_deref(), Some("3b"));
    assert_eq!(a.sections[1].files.as_slice(), [5..8]);
    assert_eq!(
        (a.sections[1].met, a.sections[1].total, a.sections[2].total),
        (1, 1, 0)
    );
    assert!(a.sections[0].files.is_empty());
}

#[test]
fn decision_ranges_keep_authored_choices_and_exclude_examples_and_recommendations() {
    let spec = doc(
        "SPEC",
        "## Decisions\n**One.** Why.\n### Q2 — Key?\n```\nChosen: example\n```\nChosen: Actual\nRejected: Other\n### Q3 — Driver?\n- A. Me (recommended: faster)\n## Scope",
    );
    let a = Artifact::parse(&spec);
    assert_eq!(a.decisions[0].lines, 0..2);
    assert_eq!(a.decisions[1].chosen, Some(6));
    assert_eq!(a.decisions[2].chosen, None);
    assert_eq!(a.decisions[2].lines, 8..10);
}

#[test]
fn shared_review_edits_preserve_unedited_bytes_and_round_trip_across_line_endings() {
    let cases: serde_json::Value = serde_json::from_str(include_str!(
        "../../internal/markdown/testdata/review-edits.json"
    ))
    .unwrap();
    for case in cases.as_array().unwrap() {
        let kind = case["kind"].as_str().unwrap();
        let index = case["index"].as_u64().unwrap() as usize;
        let answer = Answer {
            choice: case["choice"].as_str().unwrap().into(),
            note: case["note"].as_str().unwrap().into(),
        };
        for newline in ["\n", "\r\n"] {
            let context = format!("{kind} {newline:?} {}", case["name"]);
            let source = case["before"].as_str().unwrap().replace('\n', newline);
            let expected = case["after"].as_str().unwrap().replace('\n', newline);
            let before = Artifact::parse(&doc(kind, &source));
            let item = &before.items[index];
            let updated = item.replace(&source, &answer).unwrap();
            assert_eq!(updated, expected, "{context}");
            let after = Artifact::parse(&doc(kind, &updated));
            let saved = &after.items[index];
            assert_eq!(saved.key, item.key, "{context}");
            assert_eq!(saved.lines.start, item.lines.start, "{context}");
            assert_eq!(saved.saved, answer, "{context}");
        }
    }
}

#[test]
fn removing_a_twin_does_not_redirect_a_pending_todo_edit_to_its_sibling() {
    let mut document = doc("TODO", "- [ ] Review\n- [ ] Review\n");
    let before = Artifact::parse(&document);
    let mut edits = Answers::default();
    edits.edit(
        "daemon",
        &document,
        &before.items[0],
        Answer {
            choice: "done".into(),
            note: "First only".into(),
        },
    );
    assert!(edits.prepare("daemon", &document, &before).is_some());
    document.text = "- [ ] Review\n".into();
    document.hash = "changed".into();
    let after = Artifact::parse(&document);
    edits.reapply("daemon", &document, &after.items[0]);
    assert!(edits.prepare("daemon", &document, &after).is_none());
    assert_eq!(
        edits.drafts[&before.items[0].key].copy(),
        "done\nFirst only"
    );
}

/// Catches the desktop reading different findings from the ones the daemon checks.
#[test]
fn audits_read_the_findings_the_daemon_checks() {
    let cases: serde_json::Value = serde_json::from_str(include_str!(
        "../../internal/markdown/testdata/audit-findings.json"
    ))
    .unwrap();
    for case in cases.as_array().unwrap() {
        let mut document = doc("AUDIT", case["text"].as_str().unwrap());
        document.tells = serde_json::from_value(case["headings"].clone()).unwrap();
        let parsed = Artifact::parse(&document);
        let mut items: Vec<_> = parsed.items.iter().collect();
        items.sort_by_key(|item| item.lines.start);
        let actual: Vec<_> = items
            .iter()
            .map(|item| {
                let section = parsed
                    .sections
                    .iter()
                    .find(|s| s.lines.contains(&item.lines.start))
                    .unwrap();
                serde_json::json!([section.title, item.id])
            })
            .collect();
        assert_eq!(
            serde_json::Value::from(actual),
            case["findings"],
            "{}",
            case["name"]
        );
    }
}

const SCREENS: &str = "# Screens\n## Menus\n### F1 — Low menu\nImpact: low\nTriage:\n\
### F2 — High menu\nImpact: high\nConfidence: low\nTriage:\n\
### F3 — Surer menu\nImpact: high\nConfidence: high\nTriage:\n\
## Dead code\n### F4 — A tell\nImpact: medium\nTriage:\n\
## Settings\n### F5 — First unrated\nTriage:\n### F6 — Second unrated\nTriage:\n\
## MENUS\n### F7 — Late menu\nImpact: medium\nTriage:\n";

fn screens(by_section: bool) -> Document {
    let mut d = doc("AUDIT", SCREENS);
    d.tells = ["Menus", "Dead code", "Settings", "MENUS"]
        .map(Into::into)
        .into();
    d.by_section = by_section;
    d
}

fn groups(a: &Artifact) -> Vec<(&str, &str)> {
    a.items
        .iter()
        .map(|i| (i.group.as_str(), i.id.as_str()))
        .collect()
}

/// Catches findings losing their section's place, or two headings with one name splitting it.
#[test]
fn a_sectioned_audit_groups_by_section_then_ranks_within_each() {
    assert_eq!(
        groups(&Artifact::parse(&screens(true))),
        [
            ("Menus", "F3"),
            ("Menus", "F2"),
            ("Menus", "F7"),
            ("Menus", "F1"),
            ("Dead code", "F4"),
            ("Settings", "F5"),
            ("Settings", "F6"),
        ]
    );
}

/// Catches section grouping reaching audits that never asked for it.
#[test]
fn an_audit_without_its_own_sections_still_groups_by_impact() {
    assert_eq!(
        groups(&Artifact::parse(&screens(false))),
        [
            ("High impact", "F3"),
            ("High impact", "F2"),
            ("Medium impact", "F4"),
            ("Medium impact", "F7"),
            ("Low impact", "F1"),
            ("Unrated", "F5"),
            ("Unrated", "F6"),
        ]
    );
}

/// Catches a declared field being swallowed by the field above it, which unrates the finding.
#[test]
fn a_declared_field_does_not_join_the_field_above_it() {
    let mut d = doc(
        "AUDIT",
        "## Evidence\n### F1 — One\nImpact: high\nExpected: blue\nand bold\nexpected: no\nTriage:\n",
    );
    d.fields = vec!["Expected".into()];
    let item = &Artifact::parse(&d).items[0];
    assert_eq!(item.group, "High impact");
    assert_eq!(item.field("Impact").unwrap().value, "high");
    assert_eq!(
        item.field("Expected").unwrap().value,
        "blue\nand bold\nexpected: no"
    );
    d.fields.clear();
    assert_eq!(Artifact::parse(&d).items[0].group, "Unrated");
}

const REPEATED: &str =
    "## Evidence\n### F1 — One\nTriage:\n### F1 — Two\nTriage:\n### F2 — Three\nTriage: defer\n";

/// Catches repeated findings disappearing, or a decision landing on the other one.
#[test]
fn a_decision_on_a_repeated_finding_changes_only_its_own_bytes() {
    let d = doc("AUDIT", REPEATED);
    let a = Artifact::parse(&d);
    assert_eq!(
        a.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
        ["F1", "F1", "F2"]
    );
    assert_eq!(a.items[2].key, "F2");
    let mut edits = Answers::default();
    let accept = Answer {
        choice: "accept".into(),
        note: String::new(),
    };
    edits.edit("daemon", &d, &a.items[1], accept);
    assert_eq!(
        edits.prepare("daemon", &d, &a).unwrap(),
        REPEATED.replace("Two\nTriage:", "Two\nTriage: accept")
    );
}

/// Catches a draft moving when two findings share everything but their section or their wording.
#[test]
fn swapping_two_findings_with_one_title_never_moves_a_draft() {
    let finding = |evidence: &str| format!("### F1 — Same\nEvidence: {evidence}\nTriage:\n");
    let (one, two) = (finding("one"), finding("two"));
    for (before, after) in [
        (
            format!("## Evidence\n{one}## Other\n{one}"),
            format!("## Other\n{one}## Evidence\n{one}"),
        ),
        (
            format!("## Evidence\n{one}{two}"),
            format!("## Evidence\n{two}{one}"),
        ),
    ] {
        let mut d = doc("AUDIT", &before);
        d.tells.push("Other".into());
        let parsed = Artifact::parse(&d);
        let mut edits = Answers::default();
        let draft = Answer {
            choice: "accept".into(),
            note: String::new(),
        };
        edits.edit("daemon", &d, &parsed.items[1], draft);
        let first = before.rfind("Triage:").unwrap();
        let mut expected = before.clone();
        expected.replace_range(first..first + 7, "Triage: accept");
        assert_eq!(edits.prepare("daemon", &d, &parsed).unwrap(), expected);
        d.text = after.clone();
        d.hash = "swapped".into();
        let parsed = Artifact::parse(&d);
        for item in &parsed.items {
            edits.reapply("daemon", &d, item);
        }
        let first = after.find("Triage:").unwrap();
        let mut expected = after;
        expected.replace_range(first..first + 7, "Triage: accept");
        assert_eq!(edits.prepare("daemon", &d, &parsed).unwrap(), expected);
    }
}

/// Catches a draft following a shared ID onto a finding it was not written for.
#[test]
fn renumbering_a_repeated_finding_detaches_its_draft() {
    for (from, to) in [
        ("### F1 — Two", "### F3 — Two"),
        ("### F1 — One\nTriage:\n", ""),
        ("### F1 — One", "### F1 — Two"),
        ("### F2 — Three", "### F1 — Three"),
    ] {
        let mut d = doc("AUDIT", REPEATED);
        let before = Artifact::parse(&d);
        let mut edits = Answers::default();
        let draft = Answer {
            choice: "accept".into(),
            note: "Second only".into(),
        };
        edits.edit("daemon", &d, &before.items[1], draft);
        d.text = REPEATED.replace(from, to);
        d.hash = "fixed".into();
        let after = Artifact::parse(&d);
        for item in &after.items {
            edits.reapply("daemon", &d, item);
        }
        assert!(edits.prepare("daemon", &d, &after).is_none(), "{to}");
        assert_eq!(
            edits.drafts[&before.items[1].key].copy(),
            "accept\nSecond only",
            "{to}"
        );
    }
}

const GEAR: &str = "### F1 — Missing icon\nEvidence: no gear icon\nTriage:\n";
const EXIT: &str = "### F1 — Missing icon\nEvidence: no exit icon\nTriage:\n";

fn sectioned(sections: &[&str], text: &str) -> Document {
    let mut d = doc("AUDIT", text);
    d.tells = sections.iter().map(|&name| name.into()).collect();
    d.by_section = true;
    d.hash = format!("{sections:?}{text}");
    d
}

/// Checks that a draft on the exit finding in `before` reaches no finding in `after`.
fn assert_exit_draft_detaches(name: &str, before: &Document, after: &Document) {
    let parsed = Artifact::parse(before);
    let exit = parsed
        .items
        .iter()
        .find(|item| {
            before.text[..].lines().nth(item.lines.start + 1) == Some("Evidence: no exit icon")
        })
        .unwrap();
    let mut edits = Answers::default();
    let draft = Answer {
        choice: "accept".into(),
        note: "Exit only".into(),
    };
    edits.edit("daemon", before, exit, draft);
    assert_eq!(
        edits.prepare("daemon", before, &parsed).unwrap(),
        before.text.replace(
            "no exit icon\nTriage:",
            "no exit icon\nTriage: accept\nExit only"
        ),
        "{name}"
    );
    let next = Artifact::parse(after);
    for item in &next.items {
        edits.reapply("daemon", after, item);
    }
    assert_eq!(edits.prepare("daemon", after, &next), None, "{name}");
    let (key, kept) = edits.drafts.first_key_value().unwrap();
    assert!(next.item(key).is_none(), "{name}");
    assert_eq!(kept.copy(), "accept\nExit only", "{name}");
}

/// Catches a decision moving to a twin that was misplaced, so unseen, when it was made.
#[test]
fn correcting_a_misspelt_section_never_hands_its_finding_a_twins_draft() {
    let exit = EXIT.replace("F1", "F2");
    assert_exit_draft_detaches(
        "a heading corrected",
        &sectioned(&["Menus"], &format!("## Setings\n{GEAR}## Menus\n{EXIT}")),
        &sectioned(
            &["Menus", "Settings"],
            &format!("## Settings\n{GEAR}## Menus\n{exit}"),
        ),
    );
}

/// Catches other edits around a hidden twin that reattach a draft by its ID alone.
#[test]
fn a_draft_never_follows_its_id_to_a_twin_outside_the_named_sections() {
    let exit = EXIT.replace("F1", "F2");
    let other = "### F1 — Third\nTriage:\n";
    let both = format!("## Settings\n{GEAR}## Menus\n{EXIT}");
    for (name, before, after) in [
        (
            "a section named in place of another",
            sectioned(&["Menus"], &both),
            sectioned(&["Settings"], &both),
        ),
        (
            "a section named and the draft's finding renumbered",
            sectioned(&["Menus"], &both),
            sectioned(
                &["Settings", "Menus"],
                &format!("## Settings\n{GEAR}## Menus\n{exit}"),
            ),
        ),
        (
            "a section named and the draft's finding deleted",
            sectioned(&["Menus"], &both),
            sectioned(
                &["Settings", "Menus"],
                &format!("## Settings\n{GEAR}## Menus\nNone.\n"),
            ),
        ),
        (
            "a twin moved in from above the first section",
            sectioned(&["Menus"], &format!("{GEAR}## Menus\n{EXIT}")),
            sectioned(&["Menus"], &format!("## Menus\n{GEAR}{exit}")),
        ),
        (
            "a twin moved in from under a later title",
            sectioned(&["Menus"], &format!("## Menus\n{EXIT}# Appendix\n{GEAR}")),
            sectioned(&["Menus"], &format!("## Menus\n{exit}{GEAR}")),
        ),
        (
            "a unique ID passed to a finding that then has a hidden twin",
            sectioned(&["Menus"], &format!("## Menus\n{EXIT}")),
            sectioned(
                &["Menus"],
                &format!("## Menus\n{exit}{GEAR}## Setings\n{other}"),
            ),
        ),
        (
            "a misplaced twin deleted",
            sectioned(&["Menus"], &both),
            sectioned(&["Menus"], &format!("## Menus\n{EXIT}")),
        ),
    ] {
        assert_exit_draft_detaches(name, &before, &after);
    }
}

/// Catches a misplaced finding changing the keys of audits whose IDs are all different.
#[test]
fn findings_with_their_own_ids_keep_plain_keys_beside_misplaced_ones() {
    let text =
        format!("### F3 — Loose\n## Menus\n{EXIT}### F2 — Next\n## Setings\n### F4 — Lost\n");
    let parsed = Artifact::parse(&sectioned(&["Menus"], &text));
    let keys: Vec<_> = parsed.items.iter().map(|item| item.key.as_str()).collect();
    assert_eq!(keys, ["F1", "F2"]);
}
