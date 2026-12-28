package status

import (
	"slices"
	"strings"
	"testing"
)

func frontedAudit(front, body string) string {
	return "---\nkind: audit\n" + front + "\n---\n\n# Screens\n\n## Summary\n\nDone.\n\n" + body
}

const (
	dashboard = "## Dashboard\n\n### F1 — One\n\nTriage:\n\n"
	settings  = "## Settings\n\nNone.\n\n"
	deadTell  = "## Dead or needlessly defensive code\n\nNone.\n\n"
	legacyAll = "## Duplicated behaviour or facts\n\nNone.\n\n" + deadTell + "## Homegrown library or platform behaviour\n\nNone.\n\n"
	everyTell = legacyAll + "## Tests that pass or fail for the wrong reason\n\nNone.\n\n"
)

// Each row catches one fault going unreported, or reported without its effect
// on the headings, the grouping and the mark.
func TestReadAuditReportsWhatItCannotMatch(t *testing.T) {
	const tellsProblem = `"tells:" must be a list using only these names: duplicated, dead, homegrown, volkswagen.`
	const sectionsProblem = `"sections:" must be a list with at least one name; put quotes round a name that holds a colon.`
	for _, tc := range []struct {
		name, text string
		want       Audit
	}{
		{"custom sections", frontedAudit("sections: [Dashboard, Settings]\nfields: [Expected, Actual]", dashboard+settings),
			Audit{Headings: []string{"Dashboard", "Settings"}, BySection: true, Fields: []string{"Expected", "Actual"}, Finished: true}},
		{"both keys", frontedAudit("tells: [dead]\nsections: [Dashboard]", dashboard+deadTell),
			Audit{Headings: []string{AuditHeadingDead, "Dashboard"}, BySection: true, Finished: true}},
		{"both keys with an old tell heading", frontedAudit("tells: [volkswagen]\nsections: [Dashboard]", dashboard+"## "+legacyVolkswagenHeading+"\n\nNone.\n"),
			Audit{Headings: []string{legacyVolkswagenHeading, "Dashboard"}, BySection: true, Finished: true}},
		{"a formatted old tell heading beside sections", frontedAudit("tells: [volkswagen]\nsections: [Dashboard]", dashboard+"## **"+legacyVolkswagenHeading+"**\n\nNone.\n"),
			Audit{Headings: []string{legacyVolkswagenHeading, "Dashboard"}, BySection: true, Finished: true}},
		{"a formatted old tell heading alone keeps the new name", frontedAudit("tells: [volkswagen]", "## **"+legacyVolkswagenHeading+"**\n\nNone.\n"),
			Audit{Headings: []string{AuditHeadingVolkswagen}, Problems: []string{`No heading is called "Tests that pass or fail for the wrong reason".`}}},
		{"a formatted summary stays unfinished without sections", strings.Replace(frontedAudit("tells: [dead]", deadTell), "## Summary", "## *Summary*", 1),
			Audit{Headings: []string{AuditHeadingDead}}},
		{"a formatted summary beside sections", strings.Replace(frontedAudit("sections: [Settings]", settings), "## Summary", "## *Summary*", 1),
			Audit{Headings: []string{"Settings"}, BySection: true, Finished: true}},
		{"a formatted heading in another case", frontedAudit("sections: [Écran FOO.rs]", "## écran `foo.rs`\n\nNone.\n"),
			Audit{Headings: []string{"écran foo.rs"}, BySection: true, Finished: true}},
		{"a number as a name", frontedAudit("sections: [404]", "## 404\n\nNone.\n"),
			Audit{Headings: []string{"404"}, BySection: true, Finished: true}},
		{"a section left framed is unfinished, not a problem", frontedAudit("sections: [Dashboard, Settings]", dashboard+"## Settings\n\n> findings\n"),
			Audit{Headings: []string{"Dashboard", "Settings"}, BySection: true}},
		{"a chosen tell left framed", frontedAudit("tells: [dead]\nsections: [Dashboard]", dashboard+"## Dead or needlessly defensive code\n\n> findings\n"),
			Audit{Headings: []string{AuditHeadingDead, "Dashboard"}, BySection: true}},
		{"no summary", "---\nsections: [Dashboard]\n---\n" + dashboard,
			Audit{Headings: []string{"Dashboard"}, BySection: true}},

		{"empty tells", frontedAudit("tells: []", everyTell),
			Audit{Headings: tellHeadings(auditTells, nil), Problems: []string{tellsProblem}, Finished: true}},
		{"scalar tells", frontedAudit("tells: dead", everyTell),
			Audit{Headings: tellHeadings(auditTells, nil), Problems: []string{tellsProblem}, Finished: true}},
		{"an unknown tell", frontedAudit("tells: [dead, nonsense]", deadTell),
			Audit{Headings: tellHeadings(auditTells, nil), Problems: []string{tellsProblem}}},
		{"a null tell", frontedAudit("tells: [dead, null]", deadTell),
			Audit{Headings: []string{AuditHeadingDead}, Problems: []string{`"tells:" holds a blank name.`}, Finished: true}},
		{"an unknown tell beside sections", frontedAudit("tells: [nonsense]\nsections: [Dashboard]", dashboard+deadTell),
			Audit{Headings: []string{AuditHeadingDead, "Dashboard"}, BySection: true, Problems: []string{tellsProblem}}},
		{"a chosen tell with no heading", frontedAudit("tells: [dead]", settings),
			Audit{Headings: []string{AuditHeadingDead}, Problems: []string{`No heading is called "Dead or needlessly defensive code".`}}},

		{"empty sections", frontedAudit("sections: []", settings),
			Audit{BySection: true, Problems: []string{sectionsProblem}}},
		{"valueless sections", frontedAudit("sections:", settings),
			Audit{BySection: true, Problems: []string{sectionsProblem}}},
		{"scalar sections", frontedAudit("sections: Settings", settings),
			Audit{BySection: true, Problems: []string{sectionsProblem}}},
		{"an unquoted colon", frontedAudit("sections: [Settings: general]", settings),
			Audit{BySection: true, Problems: []string{sectionsProblem}}},
		{"a null and a blank name", frontedAudit(`sections: [Settings, null, " "]`, settings),
			Audit{Headings: []string{"Settings"}, BySection: true, Problems: []string{`"sections:" holds a blank name.`}}},
		{"line breaks in names", frontedAudit("sections: [\"Set\\rtings\", Settings]\nfields: [\"Expected\\nActual\"]", settings),
			Audit{Headings: []string{"Settings"}, BySection: true, Problems: []string{`"sections:" holds a name with a line break or control character.`, `"fields:" holds a name with a line break or control character.`}}},
		{"a misspelt name", frontedAudit("sections: [Dashbord, Settings]", dashboard+settings),
			Audit{Headings: []string{"Settings"}, BySection: true, Problems: []string{`No heading is called "Dashbord".`, `"Dashboard" holds 1 finding but the frontmatter does not name it.`}}},
		{"the summary as a section", frontedAudit("sections: [summary, Settings]", settings),
			Audit{Headings: []string{"Settings"}, BySection: true, Problems: []string{`"summary" cannot be a section for findings.`}}},
		{"a repeated name", frontedAudit("sections: [Settings, settings]", settings),
			Audit{Headings: []string{"Settings"}, BySection: true, Problems: []string{`"settings" is listed more than once in "sections:".`}}},
		{"a tell's heading as a section", frontedAudit("tells: [dead]\nsections: [Settings, Dead or needlessly defensive code]", settings+deadTell),
			Audit{Headings: []string{AuditHeadingDead, "Settings"}, BySection: true, Problems: []string{`"Dead or needlessly defensive code" is already chosen by "tells:", so "sections:" must not list it.`}}},
		{"an unknown tell never blames a section that repeats one", frontedAudit("tells: [nonsense]\nsections: [Dead or needlessly defensive code]", deadTell),
			Audit{Headings: []string{AuditHeadingDead}, BySection: true, Problems: []string{tellsProblem}}},
		{"two headings with one spelling", frontedAudit("sections: [Settings]", settings+settings),
			Audit{Headings: []string{"Settings"}, BySection: true, Problems: []string{`2 headings are called "Settings".`}}},
		{"two headings with one name", frontedAudit("sections: [Settings]", settings+"## SETTINGS\n\nNone.\n"),
			Audit{Headings: []string{"Settings", "SETTINGS"}, BySection: true, Problems: []string{`2 headings are called "Settings".`}}},

		{"a mistyped key", frontedAudit("section: [Dashboard]", legacyAll+dashboard),
			Audit{Headings: tellHeadings(tellsNamed(legacyTells), nil), Problems: []string{`"Dashboard" holds 1 finding but the frontmatter does not name it.`}, Finished: true}},
		{"many misplaced findings", frontedAudit("sections: [Settings]", settings+"### F0 — Fine\n\n"+dashboard+"### F2 — Two\n\n"+"## Dashboard\n\n### F3 — Three\n\n# Appendix\n\n### F4 — Four\n\n### F5 — Five\n"),
			Audit{Headings: []string{"Settings"}, BySection: true, Problems: []string{`"Dashboard" holds 3 findings but the frontmatter does not name it.`, `The document has 2 findings outside any "##" section.`}}},
		{"findings in the summary", "---\nsections: [Settings]\n---\n## Summary\n\n### F1 — One\n\n" + settings,
			Audit{Headings: []string{"Settings"}, BySection: true, Problems: []string{`"Summary" holds 1 finding, which must move to another section.`}}},
		{"findings under a blank heading", frontedAudit("sections: [Settings]", settings+"##\n\n### F1 — One\n"),
			Audit{Headings: []string{"Settings"}, BySection: true, Problems: []string{`A section with no name holds 1 finding.`}}},
		{"an ID shared with a finding outside any section", frontedAudit("sections: [Dashboard]", dashboard+"# Appendix\n\n### F1 — Other\n"),
			Audit{Headings: []string{"Dashboard"}, BySection: true, Problems: []string{`The document has 1 finding outside any "##" section.`, `F1 is used by more than one finding. Renumber the repeats.`}}},
		{"shared IDs", frontedAudit("sections: [Dashboard, Settings]", dashboard+"### F2 — Two\n\n### F2 — Again\n\n## Settings\n\n### F1 — Other\n\n### F2 — Third\n"),
			Audit{Headings: []string{"Dashboard", "Settings"}, BySection: true, Problems: []string{`F2 and F1 are each used by more than one finding. Renumber the repeats.`}}},

		{"three shared IDs", frontedAudit("sections: [Settings]", settings+strings.Repeat("### F2 — A\n\n### F4 — B\n\n### F7 — C\n\n", 2)),
			Audit{Headings: []string{"Settings"}, BySection: true, Problems: []string{`F2, F4 and F7 are each used by more than one finding. Renumber the repeats.`}}},
		{"no custom fields", frontedAudit("sections: [Settings]\nfields: []", settings),
			Audit{Headings: []string{"Settings"}, BySection: true, Finished: true}},
		{"bad field names", frontedAudit(`sections: [Settings]
fields: ["a: b", Expected, Triage, Expected, expected, null]`, settings),
			Audit{Headings: []string{"Settings"}, BySection: true, Fields: []string{"Expected", "expected"}, Problems: []string{
				`The field name "a: b" must not hold a colon.`,
				`"Triage" cannot be a custom field, because it holds the decision.`,
				`"Expected" is listed more than once in "fields:".`,
				`"fields:" holds a blank name.`,
			}}},
		{"a field with an unquoted colon keeps the others", frontedAudit("sections: [Settings]\nfields: [Expected, Actual: now, Cost]", settings),
			Audit{Headings: []string{"Settings"}, BySection: true, Fields: []string{"Expected", "Cost"}, Problems: []string{`"fields:" must be a list of names; put quotes round a name that YAML would misread.`}}},
		{"scalar fields", frontedAudit("sections: [Settings]\nfields: Expected", settings),
			Audit{Headings: []string{"Settings"}, BySection: true, Problems: []string{`"fields:" must be a list of names; put quotes round a name that YAML would misread.`}}},

		{"malformed frontmatter reports only itself", frontedAudit("sections: [Dashbord", dashboard+everyTell),
			Audit{Headings: tellHeadings(auditTells, nil), Problems: []string{auditMalformedProblem}, Finished: true}},
		{"unclosed frontmatter reports only itself", "---\nsections: [Dashbord]\n\n## Summary\n\nDone.\n\n" + dashboard,
			Audit{Headings: tellHeadings(tellsNamed(legacyTells), nil), Problems: []string{auditUnclosedProblem}}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got := ReadAudit(tc.text)
			if !slices.Equal(got.Headings, tc.want.Headings) {
				t.Errorf("Headings = %q, want %q", got.Headings, tc.want.Headings)
			}
			if !slices.Equal(got.Fields, tc.want.Fields) {
				t.Errorf("Fields = %q, want %q", got.Fields, tc.want.Fields)
			}
			if !slices.Equal(got.Problems, tc.want.Problems) {
				t.Errorf("Problems = %q, want %q", got.Problems, tc.want.Problems)
			}
			if got.BySection != tc.want.BySection || got.Finished != tc.want.Finished {
				t.Errorf("BySection, Finished = %v, %v, want %v, %v", got.BySection, got.Finished, tc.want.BySection, tc.want.Finished)
			}
		})
	}
}

// Catches the stage mark judging a custom audit by the tell headings.
func TestACustomAuditFillsResearchOnlyWithoutProblems(t *testing.T) {
	complete := frontedAudit("sections: [Dashboard, Settings]", dashboard+settings)
	for _, tc := range []struct {
		name, body string
		want       bool
	}{
		{"complete", complete, true},
		{"framed", strings.Replace(complete, "None.", "> findings", 1), false},
		{"a misspelt name", strings.Replace(complete, "[Dashboard", "[Dashbord", 1), false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			dir := thoughtsDir(t.TempDir())
			dir.write(t, auditsDir, "A1-screens.md", tc.body)
			if got := stagesIn(string(dir)).Research; got != tc.want {
				t.Fatalf("Research = %v, want %v", got, tc.want)
			}
		})
	}
}
