package diagram

import (
	"fmt"
	"math"
	"slices"
	"strconv"
	"strings"
	"unicode/utf8"

	"github.com/d2lang/d2/d2graph"
	"github.com/d2lang/d2/d2target"
	"github.com/d2lang/d2/lib/color"
	"github.com/d2lang/d2/lib/geo"
	"github.com/d2lang/d2/lib/label"
	"github.com/d2lang/d2/lib/shape"
	"github.com/d2lang/d2/lib/textmeasure"
	"github.com/rivo/uniseg"

	"github.com/kieranajp/qrouton/internal/theme"
)

const (
	nameSize   = 16
	detailSize = 14
	crustDepth = 5
	corner     = 3
	lineWidth  = 2

	emojiEms = 1.25
	keycap   = "\u20e3"
	asEmoji  = "\ufe0f"

	// Above this a fill needs dark text to stay readable.
	lightFill = 0.45
)

// Suffixes keep the added shapes from standing in for the box an arrow meets.
const (
	crustSuffix  = " crust"
	nameSuffix   = " name"
	detailSuffix = " detail"

	passThroughClass = "qrouton-pass-through"
)

// d2 has no field for a class header's fill or for its dark code colours. The
// header rule matches our own fill only, so an author's stays.
const styleRule = `<style type="text/css">` +
	`.d2-svg .class_header[fill="` + boxDetail + `"]{fill:` + raisedFill + `}` +
	`.d2-svg .light-code{display:none}.d2-svg .dark-code{display:block}` +
	`.d2-svg .` + passThroughClass + `{pointer-events:none}` +
	`</style>`

func addStyleRule(svg string) (string, error) {
	at := strings.LastIndex(svg, svgClose)
	if at < 0 {
		return "", ErrMalformedSVG
	}
	return svg[:at] + styleRule + svg[at:], nil
}

// restyle repaints a laid-out diagram in the look of the boards. It changes no
// outer size, so the arrows still meet what d2 routed them to.
func restyle(diagram *d2target.Diagram, graph *d2graph.Graph, measure measurer) {
	if graph.Root.Style.Fill == nil {
		diagram.Root.Fill = noColour
	}

	objects := make(map[string]*d2graph.Object, len(graph.Objects))
	for _, object := range graph.Objects {
		objects[object.AbsID()] = object
	}
	shapes := make([]d2target.Shape, 0, len(diagram.Shapes))
	for _, drawn := range diagram.Shapes {
		if object, ok := objects[drawn.ID]; ok {
			shapes = append(shapes, dress(drawn, object, measure)...)
		} else {
			shapes = append(shapes, drawn)
		}
	}
	diagram.Shapes = shapes

	// d2 exports edges in order, and lifelines share one ID.
	for at := range diagram.Connections {
		line(&diagram.Connections[at], graph.Edges[at], measure)
	}
}

// dress returns the shape with whatever has to be drawn around it, back first.
func dress(drawn d2target.Shape, object *d2graph.Object, measure measurer) []d2target.Shape {
	style := object.Style
	switch {
	case drawn.Type == d2target.ShapeText, drawn.Type == d2target.ShapeImage:
		inherit(&drawn.Color, style.FontColor, boxName)
		return []d2target.Shape{drawn}

	case drawn.Type == d2target.ShapeCode:
		if style.StrokeWidth == nil && style.Stroke == nil {
			drawn.StrokeWidth = 0
		}
		return []d2target.Shape{drawn}

	case object.IsSequenceDiagramGroup():
		flat(&drawn, style, groupFill, boxName)
		// d2 multiplies a group into the page, which only darkens a dark one.
		drawn.Blend = false
		// The label has to hide the lifeline that shows through the group.
		drawn.LabelFill = groupLabelFill
		if style.Fill != nil {
			drawn.LabelFill = drawn.Fill
			drawn.Fill = seeThrough(drawn.Fill)
		}
		outline(&drawn, style)
		return []d2target.Shape{drawn}

	case object.OuterSequenceDiagram() != nil && !object.Parent.IsSequenceDiagram():
		if accented(drawn.Classes) {
			flat(&drawn, style, accentFill, accentName)
		} else {
			flat(&drawn, style, raisedFill, boxName)
		}
		return []d2target.Shape{drawn}

	case object.OuterSequenceDiagram() == nil &&
		(object.IsContainer() || object.IsGridDiagram() || object.IsSequenceDiagram()):
		flat(&drawn, style, containerFill(int(object.Level())), containerLabel)
		if style.FontSize == nil && drawn.Language == "" {
			height := drawn.LabelHeight
			drawn.FontSize = nameSize
			measure.text(&drawn.Text)
			// Keeping d2's height holds a one-line label clear of its container.
			if !strings.Contains(drawn.Label, "\n") {
				drawn.LabelHeight = height
			}
		}
		outline(&drawn, style)
		return []d2target.Shape{drawn}

	case drawn.Type == d2target.ShapeClass, drawn.Type == d2target.ShapeSQLTable:
		return withCrust(table(drawn, style), boxCrust)
	}
	return box(drawn, object, measure)
}

func box(drawn d2target.Shape, object *d2graph.Object, measure measurer) []d2target.Shape {
	style := object.Style
	fill, crust, name, detail := boxFill, boxCrust, boxName, boxDetail
	if accented(drawn.Classes) {
		fill, crust, name, detail = accentFill, accentCrust, accentName, accentDetail
	}
	if style.Fill != nil {
		fill, crust, name, detail = style.Fill.Value, darker(style.Fill.Value), boxName, boxDetail
		if light(fill) {
			name, detail = accentName, accentName
		}
	}
	if label.FromString(drawn.LabelPosition).IsOutside() {
		name, detail = boxName, boxDetail
	}
	if style.FontColor != nil {
		name, detail = style.FontColor.Value, style.FontColor.Value
	}

	drawn.Fill = fill
	drawn.Color = name
	if style.Bold == nil {
		drawn.Bold = true
	}
	if style.BorderRadius == nil {
		drawn.BorderRadius = corner
	}
	switch {
	case style.Stroke != nil:
	case style.StrokeWidth != nil, style.StrokeDash != nil, drawn.DoubleBorder:
		drawn.Stroke = lineColour
	case drawn.ThreeDee:
		drawn.Stroke = boxCrust
	case drawn.Type == d2target.ShapeCylinder, drawn.Type == d2target.ShapeQueue:
		// The outline is what draws the lid.
		drawn.Stroke = crust
	default:
		bare(&drawn)
	}
	ink(&drawn, style)

	if drawn.Label != "" && drawn.Language == "" {
		measure.text(&drawn.Text)
	}
	made := []d2target.Shape{drawn}
	if !drawn.ThreeDee && !drawn.Multiple && !drawn.Shadow {
		made = withCrust(drawn, crust)
	}
	last := len(made) - 1
	texts := lift(&made[last], object, detail, measure)
	return append(made, texts...)
}

// outline marks a flat shape as the accent.
func outline(drawn *d2target.Shape, style d2graph.Style) {
	if !accented(drawn.Classes) || style.Stroke != nil {
		return
	}
	drawn.Stroke = accentFill
	if style.StrokeWidth == nil {
		drawn.StrokeWidth = lineWidth
	}
}

// flat paints a shape that sits on the ground instead of standing on a crust.
func flat(drawn *d2target.Shape, style d2graph.Style, fill, name string) {
	if style.Fill == nil {
		drawn.Fill = fill
	} else if !label.FromString(drawn.LabelPosition).IsOutside() {
		if name = boxName; light(drawn.Fill) {
			name = accentName
		}
	}
	inherit(&drawn.Color, style.FontColor, name)
	if style.BorderRadius == nil {
		drawn.BorderRadius = corner
	}
	switch {
	case style.Stroke != nil:
		if style.StrokeWidth == nil {
			drawn.StrokeWidth = lineWidth
		}
	case style.StrokeWidth != nil, style.StrokeDash != nil, drawn.DoubleBorder:
		drawn.Stroke = lineColour
		if style.StrokeWidth == nil {
			drawn.StrokeWidth = lineWidth
		}
	default:
		bare(drawn)
	}
	ink(drawn, style)
}

// bare takes a shape's outline off.
func bare(drawn *d2target.Shape) {
	drawn.Stroke = drawn.Fill
	drawn.StrokeWidth = 0
}

// ink colours a formula, which d2 writes in the outline's colour. The two
// share a field, so the outline follows.
func ink(drawn *d2target.Shape, style d2graph.Style) {
	if drawn.Language == latex && style.Stroke == nil {
		drawn.Stroke = drawn.Color
	}
}

// table paints a class or a SQL table. d2 draws the body in the stroke colour,
// and the outline, the header and a class's field names in the fill.
func table(drawn d2target.Shape, style d2graph.Style) d2target.Shape {
	name := boxName
	if style.Fill == nil {
		drawn.Fill = boxDetail
		if accented(drawn.Classes) {
			drawn.Fill, name = accentFill, accentName
		}
	} else if light(drawn.Fill) {
		name = accentName
	}
	inherit(&drawn.Stroke, style.Stroke, boxFill)
	inherit(&drawn.Color, style.FontColor, name)
	if style.StrokeWidth == nil {
		drawn.StrokeWidth = 1
	}
	drawn.PrimaryAccentColor = theme.Blue
	drawn.SecondaryAccentColor = theme.Green
	drawn.NeutralAccentColor = boxDetail
	if light(drawn.Stroke) {
		drawn.NeutralAccentColor = accentName
	}
	return drawn
}

// withCrust takes the crust's depth out of the shape's own height and puts a
// bare copy behind it, that much lower.
func withCrust(drawn d2target.Shape, crust string) []d2target.Shape {
	if crust == noColour || drawn.Height <= 2*crustDepth {
		return []d2target.Shape{drawn}
	}
	drawn.Height -= crustDepth

	under := drawn
	under.ID += crustSuffix
	under.Pos.Y += crustDepth
	under.Fill, under.Stroke = crust, crust
	under.FillPattern, under.StrokeDash, under.DoubleBorder = "", 0, false
	under.Text = d2target.Text{}
	under.Link, under.PrettyLink, under.Tooltip, under.TooltipPosition, under.Icon = "", "", "", "", nil
	if drawn.Type == d2target.ShapeClass || drawn.Type == d2target.ShapeSQLTable {
		under.Type = d2target.ShapeRectangle
		under.Class, under.SQLTable = d2target.Class{}, d2target.SQLTable{}
	}
	return []d2target.Shape{under, drawn}
}

// lift takes a label of two or more lines off its box and returns it as a name
// with the remaining lines under it.
func lift(drawn *d2target.Shape, object *d2graph.Object, detail string, measure measurer) []d2target.Shape {
	first, rest, found := strings.Cut(drawn.Label, "\n")
	position := label.FromString(drawn.LabelPosition)
	if !found || drawn.Language != "" || position.IsBorder() ||
		strings.TrimSpace(first) == "" || strings.TrimSpace(rest) == "" {
		return nil
	}
	corner := labelCorner(*drawn, position)

	name := d2target.BaseShape()
	name.ID = drawn.ID + nameSuffix
	name.Type = d2target.ShapeText
	name.Fill, name.Stroke, name.StrokeWidth = noColour, noColour, 0
	name.Opacity, name.ZIndex, name.Level = drawn.Opacity, drawn.ZIndex, drawn.Level
	name.LabelPosition = label.InsideMiddleCenter.String()
	name.Text = drawn.Text
	if drawn.Link != "" || drawn.Tooltip != "" {
		name.Classes = []string{passThroughClass}
	}

	under := *name
	under.ID = drawn.ID + detailSuffix
	under.Color = detail
	if object.Style.Bold == nil {
		under.Bold = false
	}
	under.FontSize = detailSize
	if object.Style.FontSize != nil {
		under.FontSize = int(math.Round(float64(drawn.FontSize) * detailSize / nameSize))
	}

	name.Label, under.Label = first, rest
	measure.text(&name.Text)
	measure.text(&under.Text)
	top := corner.Y + float64(drawn.LabelHeight-name.LabelHeight-under.LabelHeight)/2
	centre := corner.X + float64(drawn.LabelWidth)/2
	for _, text := range []*d2target.Shape{name, &under} {
		text.Width, text.Height = text.LabelWidth, text.LabelHeight
		text.Pos = d2target.NewPoint(int(math.Round(centre-float64(text.Width)/2)), int(math.Round(top)))
		top += float64(text.Height)
	}
	drawn.Label = ""
	return []d2target.Shape{*name, under}
}

// labelCorner is where d2 would have started the label.
func labelCorner(drawn d2target.Shape, position label.Position) *geo.Point {
	outer := geo.NewBox(geo.NewPoint(float64(drawn.Pos.X), float64(drawn.Pos.Y)), float64(drawn.Width), float64(drawn.Height))
	outline := shape.NewShape(d2target.DSL_SHAPE_TO_SHAPE_TYPE[drawn.Type], outer)
	if drawn.ContentAspectRatio != nil {
		outline.SetInnerBoxAspectRatio(*drawn.ContentAspectRatio)
	}
	around := outline.GetInnerBox()
	if position.IsOutside() {
		around = outer
		raised := 0
		switch {
		case drawn.ThreeDee && drawn.Type == d2target.ShapeHexagon:
			raised = d2target.THREE_DEE_OFFSET / 2
		case drawn.ThreeDee:
			raised = d2target.THREE_DEE_OFFSET
		case drawn.Multiple:
			raised = d2target.MULTIPLE_OFFSET
		}
		around.TopLeft.Y -= float64(raised)
		around.Height += float64(raised)
		if drawn.ThreeDee {
			raised = d2target.THREE_DEE_OFFSET
		}
		around.Width += float64(raised)
	}
	return position.GetPointOnBox(around, label.PADDING, float64(drawn.LabelWidth), float64(drawn.LabelHeight))
}

func line(drawn *d2target.Connection, edge *d2graph.Edge, measure measurer) {
	style := edge.Style
	stroke := lineColour
	if accented(drawn.Classes) {
		stroke = accentFill
	}
	inherit(&drawn.Stroke, style.Stroke, stroke)

	text := boxDetail
	if style.Fill != nil && light(drawn.Fill) {
		text = accentName
	}
	inherit(&drawn.Color, style.FontColor, text)
	if style.Italic == nil {
		drawn.Italic = false
	}
	measure.edge(edge)
	drawn.FontSize = edgeSize(edge)
	drawn.LabelWidth, drawn.LabelHeight = edge.LabelDimensions.Width, edge.LabelDimensions.Height
	resize := func(end *d2target.Text, arrowhead *d2graph.Attributes) {
		if end != nil && arrowhead != nil {
			end.LabelWidth, end.LabelHeight = arrowhead.LabelDimensions.Width, arrowhead.LabelDimensions.Height
			inherit(&end.Color, arrowhead.Style.FontColor, boxDetail)
		}
	}
	resize(drawn.SrcLabel, edge.SrcArrowhead)
	resize(drawn.DstLabel, edge.DstArrowhead)
}

// measurer sizes text as it is finally drawn.
type measurer struct {
	ruler *textmeasure.Ruler
	fonts families
}

func (m measurer) size(text d2target.MText, mono bool) d2target.TextDimensions {
	family := m.fonts.text
	if mono {
		family = m.fonts.mono
	}
	found := *d2graph.GetTextDimensions(nil, m.ruler, &text, family)
	width := func(sample string) float64 {
		text.Text = sample
		return float64(d2graph.GetTextDimensions(nil, m.ruler, &text, family).Width)
	}
	lines, wide := standIns(text.Text)
	if !wide {
		return found
	}
	// Widths come in whole units, so take the advance over many.
	one := width("M")
	advance := (width(strings.Repeat("M", 65)) - one) / 64
	found.Width = 0
	for _, line := range lines {
		extra := line.ems*float64(text.FontSize) - float64(line.count)*advance
		found.Width = max(found.Width, int(math.Ceil(width(line.text)+extra+advance-one)))
	}
	return found
}

type wideLine struct {
	text  string
	count int
	ems   float64
}

// standIns puts an M for each character too wide for the bundled fonts and adds
// up the widths they take a line. d2 counts every part of a joined emoji.
func standIns(text string) ([]wideLine, bool) {
	var lines []wideLine
	wide := false
	for _, source := range strings.Split(text, "\n") {
		var line wideLine
		var stand strings.Builder
		for clusters := uniseg.NewGraphemes(source); clusters.Next(); {
			cluster := clusters.Str()
			if clusters.Width() < 2 && !strings.Contains(cluster, keycap) {
				stand.WriteString(cluster)
				continue
			}
			wide = true
			line.count++
			line.ems += wideEms(cluster)
			stand.WriteByte('M')
		}
		line.text = stand.String()
		lines = append(lines, line)
	}
	return lines, wide
}

// wideEms is the usual advance in Noto Color Emoji and Apple Color Emoji, and in
// Chinese, Japanese and Korean fonts for the rest.
func wideEms(cluster string) float64 {
	first, _ := utf8.DecodeRuneInString(cluster)
	pictures := first >= 0x1f000 && first < 0x20000 || first >= 0x2000 && first < 0x2c00
	if pictures || strings.Contains(cluster, keycap) || strings.Contains(cluster, asEmoji) {
		return emojiEms
	}
	return 1
}

func (m measurer) text(text *d2target.Text) {
	found := m.size(d2target.MText{
		Text: text.Label, FontSize: text.FontSize, IsBold: text.Bold, IsItalic: text.Italic,
	}, text.FontFamily == monoFont)
	text.LabelWidth, text.LabelHeight = found.Width, found.Height
}

// edge sets the size of an edge's labels. Measuring again changes nothing, as
// nested diagrams lay the same edge out more than once.
func (m measurer) edge(edge *d2graph.Edge) {
	style := edge.Style
	mono := style.Font != nil && style.Font.Value == monoFont
	text := d2target.MText{
		FontSize: edgeSize(edge),
		IsBold:   isTrue(style.Bold),
		IsItalic: isTrue(style.Italic),
	}
	if edge.Label.Value != "" && edge.Language == "" {
		text.Text = edge.Label.Value
		edge.LabelDimensions = m.size(text, mono)
	}
	// d2 always draws these in italics.
	text.IsBold, text.IsItalic = false, true
	for _, arrowhead := range []*d2graph.Attributes{edge.SrcArrowhead, edge.DstArrowhead} {
		if arrowhead != nil && arrowhead.Label.Value != "" {
			text.Text = arrowhead.Label.Value
			arrowhead.LabelDimensions = m.size(text, false)
		}
	}
}

func edgeSize(edge *d2graph.Edge) int {
	if edge.Style.FontSize == nil && edge.Language == "" {
		return detailSize
	}
	return edge.Text().FontSize
}

func isTrue(value *d2graph.Scalar) bool {
	if value == nil {
		return false
	}
	set, err := strconv.ParseBool(value.Value)
	return err == nil && set
}

func inherit(field *string, author *d2graph.Scalar, fallback string) {
	*field = fallback
	if author != nil {
		*field = author.Value
	}
}

func accented(classes []string) bool { return slices.Contains(classes, accentClass) }

func containerFill(level int) string {
	at := max(level, 1) - 1
	if last := len(containerFills) - 1; at > last {
		at = last - (at-last)%2
	}
	return containerFills[at]
}

// solid stands one colour in for a fill: a gradient's last stop, or itself.
func solid(fill string) string {
	if !color.IsGradient(fill) {
		return strings.ToLower(fill)
	}
	gradient, err := color.ParseGradient(fill)
	if err != nil || len(gradient.ColorStops) == 0 {
		return noColour
	}
	return gradient.ColorStops[len(gradient.ColorStops)-1].Color
}

// seeThrough halves a plain colour's opacity and leaves a gradient alone.
func seeThrough(fill string) string {
	switch {
	case color.IsGradient(fill), solid(fill) == noColour:
		return fill
	case len(fill) == len("#rgb") && fill[0] == '#':
		return fill + "8"
	case fill[0] == '#':
		return fill + "80"
	}
	named := color.Name2RGB(fill)
	return fmt.Sprintf("#%02x%02x%02x80", named.Red, named.Green, named.Blue)
}

func light(fill string) bool {
	fill = solid(fill)
	if fill == noColour {
		return false
	}
	level, err := color.Luminance(fill)
	return err == nil && level > lightFill
}

// darker is the crust under a fill, or none when there is nothing to stand on.
func darker(fill string) string {
	fill = solid(fill)
	if fill == noColour {
		return noColour
	}
	made, err := color.Darken(fill)
	if err != nil {
		return noColour
	}
	return made
}
