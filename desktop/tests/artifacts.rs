use qrouton_gpui::{
    answers::Answers,
    artifacts::{Answer, Artifact},
};
use qrouton_rpc::v1::Document;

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
    assert!(
        edits
            .prepare("daemon", &d, &changed)
            .unwrap()
            .contains("Changed?")
    );
    let sent = edits.drafts.clone();
    edits.pending = true;
    edits.edit(
        "daemon",
        &d,
        &changed.items[0],
        Answer {
            choice: "A".into(),
            note: "Keep typing".into(),
        },
    );
    edits.saved("daemon", "remote", "mine", &sent);
    d.hash = "mine".into();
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
fn a_parent_note_typed_while_saving_a_child_stays_available_after_its_key_changes() {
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
    let submitted = answers.drafts.clone();
    let text = answers.prepare("here", &d, &a).unwrap();
    answers.pending = true;
    answers.edit(
        "here",
        &d,
        &a.items[0],
        Answer {
            choice: "open".into(),
            note: "Still typing".into(),
        },
    );
    answers.saved("here", &d.hash, "mine", &submitted);
    d.hash = "mine".into();
    d.text = text;
    let next = Artifact::parse(&d);
    assert!(answers.prepare("here", &d, &next).is_none());
    assert_eq!(
        answers.conflicts("here", &d, &next).unwrap().1.answer.note,
        "Still typing"
    );
    assert!(answers.message.is_none());
}
