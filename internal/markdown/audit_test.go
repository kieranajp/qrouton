package markdown

import (
	"encoding/json"
	"os"
	"slices"
	"strings"
	"testing"
)

// Catches Go and the desktop reading different findings from one audit.
func TestAuditSectionsReadsTheFindingsTheDesktopReads(t *testing.T) {
	data, err := os.ReadFile("testdata/audit-findings.json")
	if err != nil {
		t.Fatal(err)
	}
	var cases []struct {
		Name, Text string
		Headings   []string
		Findings   [][2]string
		Outside    []string
	}
	if err := json.Unmarshal(data, &cases); err != nil {
		t.Fatal(err)
	}
	for _, tc := range cases {
		t.Run(tc.Name, func(t *testing.T) {
			sections, outside := AuditSections(tc.Text)
			var got [][2]string
			for _, section := range sections {
				if !slices.ContainsFunc(tc.Headings, func(name string) bool { return strings.EqualFold(name, section.Name) }) {
					continue
				}
				for _, id := range section.Findings {
					got = append(got, [2]string{section.Name, id})
				}
			}
			if !slices.Equal(got, tc.Findings) {
				t.Errorf("findings = %q, want %q", got, tc.Findings)
			}
			if !slices.Equal(outside, tc.Outside) {
				t.Errorf("outside = %q, want %q", outside, tc.Outside)
			}
		})
	}
}

// Catches content under a later title filling the section above it.
func TestAuditSectionStateStopsAtTheNextTitle(t *testing.T) {
	sections, _ := AuditSections("## Empty\n\n## *Framed*\n\n> later\n\n# Appendix\n\ntext\n\n## Filled\n\nNone.\n")
	want := []AuditSection{
		{Source: "Empty", Name: "Empty", State: SectionEmpty},
		{Source: "*Framed*", Name: "Framed", State: SectionFramed},
		{Source: "Filled", Name: "Filled", State: SectionAnswered},
	}
	if !slices.EqualFunc(sections, want, func(a, b AuditSection) bool {
		return a.Source == b.Source && a.Name == b.Name && a.State == b.State
	}) {
		t.Fatalf("sections = %+v, want %+v", sections, want)
	}
}
