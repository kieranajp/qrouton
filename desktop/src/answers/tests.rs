use super::*;

const TODO: &str = "# Ship\n\n- [ ] First\n- [ ] Second\n- [ ] Third\n";
const AUDIT: &str = "# Review\n\n## Tests\n\n\
### F1 — One\nEvidence: It is so.\nTriage:\n\n\
### F2 — Two\nEvidence: It is so.\nTriage: accept\nKeep\n\n\
### F3 — Three\nEvidence: It is so.\nTriage:\n";

struct Page {
    edits: Answers,
    doc: Arc<Document>,
    items: Artifact,
    version: usize,
}

impl Page {
    fn new(kind: &str, text: &str) -> Self {
        let doc = Arc::new(Document {
            format: "markdown".into(),
            kind: Some(kind.into()),
            tells: vec!["Tests".into()],
            text: text.into(),
            hash: "v0".into(),
            ..Default::default()
        });
        let mut page = Self {
            edits: Answers::default(),
            items: Artifact::parse(&doc),
            doc,
            version: 0,
        };
        page.edits.carry("here", &page.doc, &page.items);
        page
    }
    /// Shows a new version of the file.
    fn show(&mut self, text: &str) {
        self.version += 1;
        self.doc = Arc::new(Document {
            text: text.into(),
            hash: format!("v{}", self.version),
            ..(*self.doc).clone()
        });
        self.items = Artifact::parse(&self.doc);
        self.edits.carry("here", &self.doc, &self.items);
    }
    fn agent(&mut self, from: &str, to: &str) {
        let text = self.doc.text.replacen(from, to, 1);
        assert_ne!(text, self.doc.text);
        self.show(&text);
    }
    fn key(&self, title: &str) -> String {
        let mut items = self.items.items.iter();
        items.find(|i| i.title == title).unwrap().key.clone()
    }
    fn write(&mut self, title: &str, choice: &str, note: &str) -> String {
        let key = self.key(title);
        let answer = Answer {
            choice: choice.into(),
            note: note.into(),
        };
        let item = self.items.item(&key).unwrap();
        self.edits.edit("here", &self.doc, item, answer);
        key
    }
    fn decide(&mut self, title: &str, choice: &str, note: &str) -> String {
        let key = self.write(title, choice, note);
        self.edits.commit(&key);
        key
    }
    fn begin(&mut self) -> Option<String> {
        self.edits.begin("here", &self.doc, &self.items, 0)
    }
    fn conflicted(&self, key: &str) -> bool {
        self.edits.conflicted("here", &self.doc, &self.items, key)
    }
}

// Catches a change anywhere in the file locking the whole list.
#[test]
fn an_edit_carries_on_when_only_another_item_changed() {
    let spec = "# Spec\n\n## Open questions\n\n### Q1 — Key?\n\n- A. Yes\n\nAnswer:\n\n### Q2 — Two\n\nAnswer:\n";
    for (kind, text, title, choice) in [
        ("TODO", TODO, "First", "done"),
        ("AUDIT", AUDIT, "One", "accept"),
        ("SPEC", spec, "Key?", "A"),
    ] {
        let mut page = Page::new(kind, text);
        let key = page.write(title, choice, "mine");
        let other = if kind == "TODO" { "Second" } else { "Two" };
        page.agent(other, "Changed");
        page.agent("# ", "Before it all\n\n# ");
        assert!(!page.conflicted(&key), "{kind}");
        page.edits.commit(&key);
        let saved = page.begin().unwrap();
        assert!(
            saved.contains("mine") && saved.contains("Changed") && saved.contains("Before"),
            "{saved}"
        );
    }
}

// Catches the agent's work being lost when the daemon refuses a save made from older text.
#[test]
fn a_refused_save_is_rebuilt_from_the_agents_text() {
    for early in [false, true] {
        let mut page = Page::new("AUDIT", AUDIT);
        page.decide("One", "reject", "mine");
        assert!(page.begin().unwrap().contains("Triage: reject\nmine"));
        // The new version can arrive before or after the refusal.
        if early {
            page.agent("Three", "Changed");
            page.edits.refuse();
        } else {
            page.edits.refuse();
            assert!(page.begin().is_none());
            page.agent("Three", "Changed");
        }
        let text = page.begin().unwrap();
        assert!(text.contains("Triage: reject\nmine") && text.contains("### F3 — Changed"));
    }
}

// Catches a carried draft that should have stopped.
#[test]
fn an_item_the_agent_changed_is_never_saved_over() {
    for (kind, text, title, choice, changes) in [
        (
            "TODO",
            TODO,
            "First",
            "done",
            &[
                ("First", "Fourth"),
                ("[ ] First", "[-] First"),
                ("First", "First — theirs"),
                ("First", "First\n  - Where: there"),
                ("- [ ] First\n", ""),
            ][..],
        ),
        (
            "AUDIT",
            AUDIT,
            "Two",
            "reject",
            &[
                ("Two", "Fourth"),
                ("Triage: accept\nKeep", "Triage: accept\nTheirs"),
                ("Triage: accept\nKeep", "Triage: defer\nKeep"),
                (
                    "### F2 — Two\nEvidence: It is so.",
                    "### F2 — Two\nEvidence: It is not.",
                ),
                ("### F2", "### F9"),
            ][..],
        ),
    ] {
        for (from, to) in changes {
            let mut page = Page::new(kind, text);
            let key = page.decide(title, choice, "mine");
            page.agent(from, to);
            assert!(page.conflicted(&key), "{to}");
            assert!(page.begin().is_none(), "{to}");
            // The rest of the list is still open.
            page.decide(
                if kind == "TODO" { "Second" } else { "One" },
                choice,
                "other",
            );
            let saved = page.begin().unwrap();
            assert!(!saved.contains("mine") && saved.contains(to), "{saved}");
            assert_eq!(page.edits.drafts[&key].answer.note, "mine");
        }
    }
}

// Catches a decision landing on the wrong one of two items that look the same.
#[test]
fn identical_todos_stop_instead_of_guessing() {
    let twins = "# Ship\n\n- [ ] Same\n- [ ] Same\n- [ ] Other\n";
    let mut page = Page::new("TODO", twins);
    let key = page.decide("Same", "done", "mine");
    page.agent("Other", "Changed");
    assert!(page.conflicted(&key));
    assert!(page.begin().is_none());
    // A twin added later is as unclear.
    let mut page = Page::new("TODO", TODO);
    let key = page.decide("First", "done", "mine");
    page.agent("- [ ] Third", "- [ ] First");
    assert!(page.conflicted(&key) && page.begin().is_none());
}

// Catches a decision moving to the other of two findings with one number and the same words.
#[test]
fn identical_findings_stop_instead_of_guessing() {
    let twin = "### F1 — Same\nEvidence: It is so.\nTriage:\n\n";
    let text = format!("# Review\n\n## Tests\n\n{twin}{twin}### F2 — Other\nTriage:\n");
    let mut page = Page::new("AUDIT", &text);
    let same = page.decide("Same", "accept", "mine");
    let other = page.decide("Other", "reject", "");
    page.agent("# Review", "# Second review");
    assert!(page.conflicted(&same) && !page.conflicted(&other));
}

// Catches a save that is refused over and over, and one that never goes again.
#[test]
fn a_refused_save_retries_once_for_each_new_file() {
    let mut page = Page::new("TODO", TODO);
    page.decide("First", "done", "mine");
    for n in 0..5 {
        assert!(page.begin().is_some(), "{n}");
        page.edits.refuse();
        assert!(page.begin().is_none(), "{n}");
        page.edits.carry("here", &page.doc, &page.items);
        assert!(page.begin().is_none(), "{n}");
        page.agent("# Ship", "# Ship it");
    }
    assert!(page.begin().is_some());
    // Any other error waits for the person.
    page.edits.failed();
    page.agent("# Ship", "# Ship it");
    assert!(page.begin().is_none() && page.edits.retryable());
    page.edits.retry();
    assert!(page.begin().unwrap().contains("- [x] First — mine"));
}

// Catches typing lost, or saved over, when the file moves on before the receipt arrives.
#[test]
fn typing_after_a_save_survives_the_agents_next_version() {
    for (stale, typed) in [(false, true), (false, false), (true, true), (true, false)] {
        let mut page = Page::new("TODO", TODO);
        let key = page.decide("First", "done", "mine");
        let saved = page.begin().unwrap();
        if typed {
            page.write("First", "done", "mine and more");
        }
        page.edits.acknowledge("landed".into());
        // The agent wrote either over the saved answer or over text it read before it.
        let base = if stale { TODO } else { &saved };
        page.show(&base.replace("Third", "Changed"));
        page.edits.reconcile("here", Some(&page.doc.clone()), 1);
        page.edits.carry("here", &page.doc, &page.items);
        assert_eq!(page.edits.drafts.contains_key(&key), stale || typed);
        assert_eq!(page.conflicted(&key), stale, "{typed}");
        if typed && !stale {
            page.edits.commit(&key);
            let text = page.begin().unwrap();
            assert!(text.contains("[x] First — mine and more") && text.contains("Changed"));
        }
    }
}

// Catches a note jumping to a notice because the agent's version beat the receipt.
#[test]
fn an_answer_that_landed_is_not_a_conflict_before_its_receipt() {
    let mut page = Page::new("TODO", TODO);
    let key = page.decide("First", "done", "mine");
    let saved = page.begin().unwrap();
    page.write("First", "done", "mine and more");
    page.show(&saved.replace("Third", "Changed"));
    assert!(!page.conflicted(&key));
    page.edits.acknowledge("landed".into());
    page.edits.reconcile("here", Some(&page.doc.clone()), 1);
    page.edits.carry("here", &page.doc, &page.items);
    assert!(!page.conflicted(&key));
    assert_eq!(page.edits.drafts[&key].answer.note, "mine and more");
}

// Catches an answer the file already holds being shown as unsaved.
#[test]
fn a_draft_the_file_already_holds_is_dropped() {
    let mut page = Page::new("TODO", TODO);
    page.write("First", "done", "two  words ");
    page.agent("[ ] First", "[x] First — two words");
    assert!(page.edits.drafts.is_empty());
    // The same words on another finding are not this decision.
    let mut page = Page::new("AUDIT", AUDIT);
    let key = page.write("One", "accept", "");
    page.agent(
        "### F1 — One\nEvidence: It is so.\nTriage:",
        "### F1 — New\nEvidence: It is so.\nTriage: accept",
    );
    assert!(page.conflicted(&key));
}

// Catches an item that vanished for a moment, as in a file read half-written, staying locked.
#[test]
fn an_item_that_comes_back_unchanged_takes_its_draft_again() {
    let mut page = Page::new("AUDIT", AUDIT);
    let key = page.decide("Three", "accept", "mine");
    for partial in ["", &AUDIT[..AUDIT.find("ree").unwrap()]] {
        page.show(partial);
        assert!(page.conflicted(&key) && page.begin().is_none());
    }
    page.show(&AUDIT.replace("Two", "Changed"));
    assert!(!page.conflicted(&key));
    assert!(page.begin().unwrap().contains("Triage: accept\nmine"));
}

// Catches a decision made against one daemon being sent to the next.
#[test]
fn a_draft_from_another_daemon_waits_for_the_person() {
    let mut page = Page::new("TODO", TODO);
    let key = page.decide("First", "done", "mine");
    page.edits.carry("next", &page.doc, &page.items);
    assert!(page.edits.conflicted("next", &page.doc, &page.items, &key));
    assert!(
        page.edits
            .begin("next", &page.doc.clone(), &page.items, 0)
            .is_none()
    );
}

// Catches a decision vanishing with its finding, and a notice for one that only moved.
#[test]
fn a_lost_decision_is_kept_but_a_renumbered_one_is_not_reported() {
    let two = "### F2 — Two\nEvidence: It is so.\nTriage: accept\nKeep\n\n";
    let lost = |page: &Page| Vec::from_iter(page.edits.lost.iter().map(|f| f.copy()));
    let mut page = Page::new("AUDIT", AUDIT);
    for (from, to) in [("F2", "F7"), ("— Two", "— Renamed"), ("Keep", "Kept")] {
        page.agent(from, to);
        assert!(lost(&page).is_empty(), "{to}");
    }
    let mut page = Page::new("AUDIT", AUDIT);
    page.agent(two, "");
    assert_eq!(lost(&page), ["F2 — Two\nAccepted\nKeep"]);
    page.agent("One", "Other");
    assert_eq!(lost(&page).len(), 1);
    // A file read half-written gets its finding back.
    page.show(AUDIT);
    assert!(lost(&page).is_empty());
    page.show("");
    assert_eq!(lost(&page).len(), 1);
    // Another finding with the same title does not stand in for the one that went.
    let same = AUDIT.replace("Three", "Two").replace("One", "Two");
    let mut page = Page::new("AUDIT", &same);
    page.agent(two, "");
    assert_eq!(lost(&page), ["F2 — Two\nAccepted\nKeep"]);
    let mut page = Page::new("AUDIT", &same);
    page.show(&same.replace("F3", "F4").replace("F2", "F3"));
    assert!(lost(&page).is_empty());
    // Another finding that takes the number with the same answer does not hide the loss.
    let bare = AUDIT
        .replace("Triage: accept\nKeep", "Triage: accept")
        .replace(
            "Three\nEvidence: It is so.\nTriage:",
            "Three\nEvidence: It is so.\nTriage: accept",
        );
    let mut page = Page::new("AUDIT", &bare);
    page.show(
        &bare
            .replace(&two.replace("\nKeep", ""), "")
            .replace("F3", "F2"),
    );
    assert_eq!(lost(&page), ["F2 — Two\nAccepted"]);
}

// Catches a decision lost without a word when another finding with its title takes its number.
#[test]
fn a_finding_that_takes_the_number_of_its_namesake_does_not_hide_the_loss() {
    let lost = |page: &Page| Vec::from_iter(page.edits.lost.iter().map(|f| f.copy()));
    let first = "### F1 — Same\nEvidence: Here.\nTriage: accept\nKeep\n\n";
    for evidence in ["There", "Here"] {
        let second = |id| format!("### {id} — Same\nEvidence: {evidence}.\nTriage:\n");
        let head = "# Review\n\n## Tests\n\n";
        let both = format!("{head}{first}{}", second("F2"));
        let mut page = Page::new("AUDIT", &both);
        page.show(&format!("{head}{}", second("F1")));
        assert_eq!(lost(&page), ["F1 — Same\nAccepted\nKeep"], "{evidence}");
        page.show(&both);
        assert!(lost(&page).is_empty(), "{evidence}");
        // The decided one takes a new number, and nothing is lost.
        let moved = first.replace("F1", "F2");
        page.show(&format!("{head}{}\n{moved}", second("F1")));
        assert!(lost(&page).is_empty(), "{evidence}");
    }
}

// Catches one note that cannot be written holding back, or being blamed on, the others.
#[test]
fn an_unwritable_note_does_not_stop_the_rest() {
    let mut page = Page::new("AUDIT", AUDIT);
    let bad = page.decide("One", "accept", "```\nopen");
    let good = page.decide("Three", "accept", "mine");
    let text = page.begin().unwrap();
    assert!(text.contains("mine") && !text.contains("```"));
    assert_eq!(page.edits.failure(&bad), Some(INVALID));
    assert_eq!(page.edits.failure(&good), None);
}

// Catches a note without a decision going with its finding.
#[test]
fn a_note_without_a_decision_is_kept_too() {
    let noted = AUDIT.replace(
        "Three\nEvidence: It is so.\nTriage:",
        "Three\nEvidence: It is so.\nTriage: ask Priya",
    );
    let mut page = Page::new("AUDIT", &noted);
    page.show(&noted[..noted.find("### F3").unwrap()]);
    assert_eq!(page.edits.lost[0].copy(), "F3 — Three\nask Priya");
}
