package status

import (
	"fmt"
	"slices"
	"strings"
	"unicode"

	"github.com/kieranajp/qrouton/internal/markdown"
	"github.com/kieranajp/qrouton/prompts"
	"go.yaml.in/yaml/v3"
)

// Audit is what an audit's frontmatter and headings say about its findings.
type Audit struct {
	Headings  []string // hold findings, spelled as the document has them
	BySection bool     // the audit has a `sections:` key
	Fields    []string // custom field names
	Problems  []string // one plain sentence each
	Finished  bool     // may fill the Research mark
}

type auditTell = prompts.AuditTell

type reporter func(format string, args ...any)

// ReadAudit is the only check of an audit's names. A problem keeps the mark
// empty only under `sections:`, so a notice never clears an older mark.
func ReadAudit(text string) Audit {
	front, fault := auditFront(text)
	chosen := chosenTells(front, fault)
	if fault != "" {
		tells := tellHeadings(chosen, sourceNames(text))
		return Audit{Headings: tells, Problems: []string{fault}, Finished: filled(text, tells)}
	}

	var audit Audit
	report := func(format string, args ...any) {
		if problem := fmt.Sprintf(format, args...); !slices.Contains(audit.Problems, problem) {
			audit.Problems = append(audit.Problems, problem)
		}
	}
	tellsNode, tellsGiven := front[tellsKey]
	tellsValid := tellsGiven && tellSlugs(tellsNode) != nil
	if tellsValid {
		if names, _ := nameList(tellsNode); slices.Contains(names, "") {
			report(auditBlankNameFormat, tellsKey)
		}
	} else if tellsGiven {
		report(auditTellsFormat, auditSlugs())
	}

	sections, outside := markdown.AuditSections(text)
	sectionsNode, bySection := front[sectionsKey]
	audit.BySection = bySection
	var tells, custom []string
	switch {
	case !bySection:
		tells = tellHeadings(chosen, sourceNames(text))
	case tellsGiven:
		tells = tellHeadings(chosen, plainNames(sections))
	}
	if bySection {
		custom = customNames(sectionsNode, tells, tellsValid, report)
	}
	if node, ok := front[fieldsKey]; ok {
		audit.Fields = fieldNames(node, report)
	}

	named := slices.Concat(tells, custom)
	for i, name := range named {
		found := headingsNamed(sections, name)
		if len(found) == 0 && (i >= len(tells) || tellsValid) {
			report(auditMissingFormat, name)
		}
		if len(found) > 1 {
			report(auditTwinFormat, len(found), found[0].Name)
		}
		for _, section := range found {
			if bySection && !slices.Contains(audit.Headings, section.Name) {
				audit.Headings = append(audit.Headings, section.Name)
			}
		}
	}
	reportMisplaced(sections, outside, named, report)
	if repeated := repeatedIDs(sections, outside); len(repeated) == 1 {
		report(auditRepeatedIDFormat, repeated[0])
	} else if last := len(repeated) - 1; last > 0 {
		report(auditRepeatedIDsFormat, strings.Join(repeated[:last], ", "), repeated[last])
	}

	if bySection {
		audit.Finished = len(audit.Problems) == 0 && customFilled(sections, named)
	} else {
		audit.Headings = tells
		audit.Finished = filled(text, tells)
	}
	return audit
}

func customNames(node yaml.Node, tells []string, tellsValid bool, report reporter) []string {
	names, ok := nameList(node)
	if !ok || len(names) == 0 {
		report(auditSectionsFormat)
		return nil
	}
	var custom []string
	for _, name := range names {
		switch {
		case name == "":
			report(auditBlankNameFormat, sectionsKey)
		case strings.ContainsFunc(name, unicode.IsControl):
			report(auditControlNameFormat, sectionsKey)
		case strings.EqualFold(name, AuditHeadingSummary):
			report(auditSummaryNameFormat, name)
		case hasName(custom, name):
			report(auditRepeatedNameFormat, name, sectionsKey)
		case hasName(tells, name):
			if tellsValid {
				report(auditTellNameFormat, name)
			}
		default:
			custom = append(custom, name)
		}
	}
	return custom
}

func fieldNames(node yaml.Node, report reporter) []string {
	names, ok := nameList(node)
	if !ok {
		report(auditFieldsFormat)
	}
	var fields []string
	for _, name := range names {
		switch {
		case name == "":
			report(auditBlankNameFormat, fieldsKey)
		case strings.ContainsFunc(name, unicode.IsControl):
			report(auditControlNameFormat, fieldsKey)
		case strings.Contains(name, fieldColon):
			report(auditFieldColonFormat, name)
		case name == triageField:
			report(auditFieldTriageFormat)
		case slices.Contains(fields, name):
			report(auditRepeatedNameFormat, name, fieldsKey)
		default:
			fields = append(fields, name)
		}
	}
	return fields
}

// auditFront is the audit's frontmatter, or the sentence that says why it
// cannot be read. A document without any has neither.
func auditFront(text string) (map[string]yaml.Node, string) {
	matter, _, line := markdown.Split(text)
	if line == 0 {
		return nil, auditUnclosedProblem
	}
	var front map[string]yaml.Node
	if err := yaml.Unmarshal([]byte(matter), &front); err != nil {
		return nil, auditMalformedProblem
	}
	return front, ""
}

// chosenTells is the legacy set for an audit with no tells key. A key it cannot
// use counts as every tell, so nothing is judged complete early.
func chosenTells(front map[string]yaml.Node, fault string) []auditTell {
	if fault == auditMalformedProblem {
		return tellsNamed(nil)
	}
	node, ok := front[tellsKey]
	if !ok {
		return tellsNamed(legacyTells)
	}
	return tellsNamed(tellSlugs(node))
}

// tellSlugs is the slugs a tells key names, and nil unless it names only tells.
func tellSlugs(node yaml.Node) []string {
	var slugs []string
	if err := node.Decode(&slugs); err != nil || len(slugs) == 0 {
		return nil
	}
	for _, slug := range slugs {
		if !slices.ContainsFunc(auditTells, func(tell auditTell) bool { return tell.Slug == slug }) {
			return nil
		}
	}
	return slugs
}

// tellsNamed is the named tells in tell order, and every tell when none is named.
func tellsNamed(slugs []string) []auditTell {
	var tells []auditTell
	for _, tell := range auditTells {
		if slugs == nil || slices.Contains(slugs, tell.Slug) {
			tells = append(tells, tell)
		}
	}
	return tells
}

// tellHeadings is each tell's heading, from the names the document's headings
// have: a renamed tell keeps its old heading in an audit that still uses it.
func tellHeadings(tells []auditTell, present []string) []string {
	var headings []string
	for _, tell := range tells {
		heading := tell.Heading
		if tell.Legacy != "" && hasName(present, tell.Legacy) && !hasName(present, tell.Heading) {
			heading = tell.Legacy
		}
		headings = append(headings, heading)
	}
	return headings
}

func sourceNames(text string) []string {
	var names []string
	for _, section := range markdown.Sections(text) {
		names = append(names, section.Name)
	}
	return names
}

func plainNames(sections []markdown.AuditSection) []string {
	var names []string
	for _, section := range sections {
		names = append(names, section.Name)
	}
	return names
}

// filled compares headings as written, so formatting in one keeps it unmatched.
func filled(text string, tells []string) bool {
	state := map[string]markdown.SectionState{}
	for _, section := range markdown.Sections(text) {
		state[strings.ToLower(section.Name)] = section.State
	}
	for _, heading := range append([]string{AuditHeadingSummary}, tells...) {
		if state[strings.ToLower(heading)] != markdown.SectionAnswered {
			return false
		}
	}
	return true
}

func customFilled(sections []markdown.AuditSection, names []string) bool {
	for _, name := range append([]string{AuditHeadingSummary}, names...) {
		found := headingsNamed(sections, name)
		if len(found) == 0 || slices.ContainsFunc(found, func(s markdown.AuditSection) bool { return s.State != markdown.SectionAnswered }) {
			return false
		}
	}
	return true
}

// nameList is the text entries of a YAML list, and whether it holds only text.
// A null entry reads as a blank name, which decoding into strings would drop.
func nameList(node yaml.Node) ([]string, bool) {
	var list []yaml.Node
	if err := node.Decode(&list); err != nil {
		return nil, false
	}
	var names []string
	for _, entry := range list {
		var name *string
		if err := entry.Decode(&name); err != nil {
			continue
		}
		if name == nil {
			name = new(string)
		}
		names = append(names, strings.TrimSpace(*name))
	}
	return names, len(names) == len(list)
}

func hasName(names []string, name string) bool {
	return slices.ContainsFunc(names, func(other string) bool { return strings.EqualFold(other, name) })
}

func headingsNamed(sections []markdown.AuditSection, name string) []markdown.AuditSection {
	var found []markdown.AuditSection
	for _, section := range sections {
		if strings.EqualFold(section.Name, name) {
			found = append(found, section)
		}
	}
	return found
}

// reportMisplaced gives one line per heading, however many findings it holds.
func reportMisplaced(sections []markdown.AuditSection, outside, named []string, report reporter) {
	var seen []string
	for _, section := range sections {
		if len(section.Findings) == 0 || hasName(named, section.Name) || hasName(seen, section.Name) {
			continue
		}
		seen = append(seen, section.Name)
		count := 0
		for _, twin := range headingsNamed(sections, section.Name) {
			count += len(twin.Findings)
		}
		switch {
		case section.Name == "":
			report(auditUntitledFormat, findingCount(count))
		case strings.EqualFold(section.Name, AuditHeadingSummary):
			report(auditSummaryFindingsFormat, section.Name, findingCount(count))
		default:
			report(auditUnnamedFormat, section.Name, findingCount(count))
		}
	}
	if len(outside) > 0 {
		report(auditOutsideFormat, findingCount(len(outside)))
	}
}

func repeatedIDs(sections []markdown.AuditSection, outside []string) []string {
	counts := map[string]int{}
	var repeated []string
	count := func(id string) {
		if counts[id]++; counts[id] == 2 {
			repeated = append(repeated, id)
		}
	}
	for _, section := range sections {
		for _, id := range section.Findings {
			count(id)
		}
	}
	for _, id := range outside {
		count(id)
	}
	return repeated
}

func findingCount(n int) string {
	if n == 1 {
		return oneFinding
	}
	return fmt.Sprintf(findingsFormat, n)
}

func auditSlugs() string {
	var slugs []string
	for _, tell := range auditTells {
		slugs = append(slugs, tell.Slug)
	}
	return strings.Join(slugs, ", ")
}
