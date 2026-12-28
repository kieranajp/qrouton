package markdown

import (
	"bytes"
	"regexp"
	"strings"

	"github.com/yuin/goldmark"
	"github.com/yuin/goldmark/ast"
	"github.com/yuin/goldmark/extension"
	gmparser "github.com/yuin/goldmark/parser"
	"github.com/yuin/goldmark/text"
	"github.com/yuin/goldmark/util"
)

// AuditSection is one `##` section of an audit, read the way the desktop reads
// it. Source is the heading as written and Name is its text without formatting.
type AuditSection struct {
	Source   string
	Name     string
	State    SectionState
	Findings []string
}

// The desktop's patterns treat Unicode spaces and digits as spaces and digits.
const (
	space    = `[\t-\r\x{85}\p{Z}]`
	notSpace = `[^\t-\r\x{85}\p{Z}]`
)

var (
	findingHeading = regexp.MustCompile(`^(F\p{Nd}+)` + space + `*[—–:-]` + space + `*` + notSpace + `.*$`)
	escaped        = regexp.MustCompile(`\\[!-/:-@\[-` + "`" + `{-~]|&(?:#[xX][0-9a-fA-F]{1,6}|#[0-9]{1,7}|[A-Za-z][A-Za-z0-9]*);`)
)

// AuditSections reads an audit's `##` sections in order. A level-one heading
// ends one. The second result is the IDs of findings outside every section.
func AuditSections(document string) ([]AuditSection, []string) {
	source := []byte(document)
	var sections []AuditSection
	var outside []string
	within := false
	for node := auditParser.Parse(text.NewReader(source)).FirstChild(); node != nil; node = node.NextSibling() {
		heading, ok := node.(*ast.Heading)
		if ok && heading.Level <= 2 {
			within = heading.Level == 2
			if within {
				sections = append(sections, AuditSection{Source: headingText(heading, source), Name: plainText(heading, source)})
			}
			continue
		}
		var id string
		if ok && heading.Level == 3 {
			if found := findingHeading.FindStringSubmatch(plainText(heading, source)); found != nil {
				id = found[1]
			}
		}
		if !within {
			if id != "" {
				outside = append(outside, id)
			}
			continue
		}
		current := &sections[len(sections)-1]
		current.State = current.State.with(node)
		if id != "" {
			current.Findings = append(current.Findings, id)
		}
	}
	return sections, outside
}

func plainText(node ast.Node, source []byte) string {
	var out bytes.Buffer
	writePlain(&out, node, source)
	return strings.TrimSpace(out.String())
}

func writePlain(out *bytes.Buffer, node ast.Node, source []byte) {
	for child := node.FirstChild(); child != nil; child = child.NextSibling() {
		switch child := child.(type) {
		case *ast.Text:
			value := child.Segment.Value(source)
			if child.IsRaw() {
				out.Write(bytes.ReplaceAll(bytes.ReplaceAll(value, []byte("\r\n"), []byte(" ")), []byte("\n"), []byte(" ")))
			} else {
				out.Write(escaped.ReplaceAllFunc(value, unescape))
			}
		case *ast.AutoLink:
			out.Write(child.Label(source))
		default:
			writePlain(out, child, source)
		}
	}
}

func unescape(match []byte) []byte {
	if match[0] == '\\' {
		return match[1:]
	}
	return util.ResolveEntityNames(util.ResolveNumericReferences(match))
}

var auditParser = goldmark.New(goldmark.WithExtensions(extension.Table), goldmark.WithParserOptions(
	// Between setext headings and thematic breaks, which also open on a dash.
	gmparser.WithBlockParsers(util.Prioritized(metadataBlock{}, 150)),
)).Parser()

var metadataKind = ast.NewNodeKind("Metadata")

type metadataNode struct{ ast.BaseBlock }

func (*metadataNode) Kind() ast.NodeKind              { return metadataKind }
func (*metadataNode) IsRaw() bool                     { return true }
func (n *metadataNode) Dump(source []byte, depth int) { ast.DumpHelper(n, source, depth, nil, nil) }

// metadataBlock hides a `---` block wherever the desktop hides one: anywhere in
// a document, when text follows the opening line and a closing line exists.
type metadataBlock struct{}

func (metadataBlock) Trigger() []byte { return []byte{'-'} }

func (metadataBlock) Open(_ ast.Node, reader text.Reader, _ gmparser.Context) (ast.Node, gmparser.State) {
	line, segment := reader.PeekLine()
	if !opensMetadata(line) {
		return nil, gmparser.NoChildren
	}
	first := true
	for rest := reader.Source()[segment.Stop:]; len(rest) > 0; first = false {
		next, after, _ := bytes.Cut(rest, []byte("\n"))
		closes := closesMetadata(next)
		if first && (closes || len(bytes.TrimSpace(next)) == 0) {
			return nil, gmparser.NoChildren
		}
		if closes {
			return &metadataNode{}, gmparser.NoChildren
		}
		rest = after
	}
	return nil, gmparser.NoChildren
}

func (metadataBlock) Continue(_ ast.Node, reader text.Reader, _ gmparser.Context) gmparser.State {
	line, _ := reader.PeekLine()
	reader.AdvanceToEOL()
	if closesMetadata(bytes.TrimSuffix(line, []byte("\n"))) {
		return gmparser.Close
	}
	return gmparser.Continue | gmparser.NoChildren
}

func (metadataBlock) Close(ast.Node, text.Reader, gmparser.Context) {}
func (metadataBlock) CanInterruptParagraph() bool                   { return true }
func (metadataBlock) CanAcceptIndentedLine() bool                   { return false }

func opensMetadata(line []byte) bool {
	rest, ok := bytes.CutPrefix(line, []byte(fence))
	return ok && len(bytes.TrimSpace(rest)) == 0
}

func closesMetadata(line []byte) bool {
	line = bytes.TrimRight(bytes.TrimSuffix(line, []byte("\r")), " ")
	return string(line) == fence || string(line) == "..."
}
