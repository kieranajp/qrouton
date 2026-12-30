package diagram

import (
	"context"
	"maps"
	"slices"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/d2lang/d2/d2target"
	"github.com/d2lang/d2/lib/label"
	d2log "github.com/d2lang/d2/lib/log"
)

// drawing compiles d2 as render does and indexes the shapes by ID.
func drawing(t *testing.T, source string) (map[string]d2target.Shape, *d2target.Diagram, measurer) {
	t.Helper()
	ruler, err := newRuler()
	if err != nil {
		t.Fatal(err)
	}
	made, _, err := compile(d2log.With(context.Background(), silent), ruler, Fence{Line: 1, Source: source})
	if err != nil {
		t.Fatal(err)
	}
	family, err := fonts()
	if err != nil {
		t.Fatal(err)
	}
	shapes := make(map[string]d2target.Shape, len(made.Shapes))
	for _, shape := range made.Shapes {
		shapes[shape.ID] = shape
	}
	return shapes, made, measurer{ruler: ruler, fonts: family}
}

// A crust added below the box would push it into the arrow d2 routed there.
func TestRestyleKeepsTheCrustInsideTheOriginalOutline(t *testing.T) {
	t.Parallel()
	shapes, made, _ := drawing(t, "a: {width: 120; height: 80}\na -> b\nb -> a\n")
	box, crust := shapes["a"], shapes["a"+crustSuffix]
	if box.Height != 75 || crust.Height != 75 || crust.Pos.Y != box.Pos.Y+5 {
		t.Errorf("box %d high at %d, crust %d high at %d; want both 75, the crust 5 lower",
			box.Height, box.Pos.Y, crust.Height, crust.Pos.Y)
	}
	if crust.Pos.X != box.Pos.X || crust.Width != box.Width {
		t.Error("the crust is not under its box")
	}
	if crust.Fill != boxCrust || box.Fill != boxFill {
		t.Errorf("box %s on %s", box.Fill, crust.Fill)
	}
	below := made.Connections[0].Route[0].Y
	if bottom := float64(crust.Pos.Y + crust.Height); below < bottom-1 || below > bottom+1 {
		t.Errorf("the arrow leaves at %v, the crust ends at %v", below, bottom)
	}
}

// d2 draws every copy's link icon, label and tooltip, so a full copy shows two.
func TestRestyleLeavesTheCrustBare(t *testing.T) {
	t.Parallel()
	shapes, _, _ := drawing(t, `a: Linked {link: https://example.com; tooltip: more; icon: "`+onePixelPNG+`"}`)
	crust := shapes["a"+crustSuffix]
	if crust.Label != "" || crust.Link != "" || crust.Tooltip != "" || crust.Icon != nil {
		t.Errorf("the crust carries %q, %q, %q, %v", crust.Label, crust.Link, crust.Tooltip, crust.Icon)
	}
	if box := shapes["a"]; box.Label != "Linked" || box.Link == "" || box.Tooltip == "" || box.Icon == nil {
		t.Error("the box lost its label, link, tooltip or icon")
	}
}

// Left alone, d2 draws "Queue\nwaits its turn" as two equal lines.
func TestRestyleSplitsATwoLineLabel(t *testing.T) {
	t.Parallel()
	shapes, _, _ := drawing(t, `q: "Queue\nwaits its turn"`)
	name, detail := shapes["q"+nameSuffix], shapes["q"+detailSuffix]
	if name.Label != "Queue" || name.FontSize != 16 || !name.Bold || name.Color != boxName {
		t.Errorf("name = %+v", name.Text)
	}
	if detail.Label != "waits its turn" || detail.FontSize != 14 || detail.Bold || detail.Color != boxDetail {
		t.Errorf("second line = %+v", detail.Text)
	}
	if detail.Pos.Y < name.Pos.Y+name.Height {
		t.Error("the second line overlaps the name")
	}
	box := shapes["q"]
	for _, line := range []d2target.Shape{name, detail} {
		if off := 2*line.Pos.X + line.Width - 2*box.Pos.X - box.Width; off < -2 || off > 2 {
			t.Errorf("%q is off centre by %d half units", line.Label, off)
		}
	}
	above, below := name.Pos.Y-box.Pos.Y, box.Pos.Y+box.Height-detail.Pos.Y-detail.Height
	if above-below > 1 || below-above > 1 {
		t.Errorf("%d above the text, %d below", above, below)
	}
	// The more lines there are, the more room the smaller ones leave to share out.
	long, _, _ := drawing(t, `q: "Name\none\ntwo\nthree\nfour\nfive"`)
	box, name, detail = long["q"], long["q"+nameSuffix], long["q"+detailSuffix]
	above, below = name.Pos.Y-box.Pos.Y, box.Pos.Y+box.Height-detail.Pos.Y-detail.Height
	if above-below > 1 || below-above > 1 {
		t.Errorf("%d above six lines, %d below", above, below)
	}
	if box.Label != "" {
		t.Error("the box still draws the whole label")
	}
}

// The skill tells authors to write the class without defining it.
func TestRestyleTurnsAnUndefinedAccentOrange(t *testing.T) {
	t.Parallel()
	shapes, made, _ := drawing(t, `a: "One\ntwo" {class: accent; link: https://example.com}
b: {class: accent; inner}
c: {shape: person; class: accent}
a -> b: {class: accent}
`)
	if shapes["a"].Fill != accentFill || shapes["a"+crustSuffix].Fill != accentCrust {
		t.Errorf("box %s on %s", shapes["a"].Fill, shapes["a"+crustSuffix].Fill)
	}
	if shapes["a"+nameSuffix].Color != accentName || shapes["a"+detailSuffix].Color != accentDetail {
		t.Error("the text is not dark on orange")
	}
	if !slices.Contains(shapes["a"+nameSuffix].Classes, passThroughClass) {
		t.Error("the lifted text blocks clicks on the box's link")
	}
	if got := made.Connections[0].Stroke; got != accentFill {
		t.Errorf("the arrow is %s", got)
	}
	if b := shapes["b"]; b.Stroke != accentFill || b.StrokeWidth == 0 || b.Fill != containerFills[0] {
		t.Errorf("the container is %s with a %d-wide %s outline", b.Fill, b.StrokeWidth, b.Stroke)
	}
	if got := shapes["c"].Color; got != boxName {
		t.Errorf("the label below the person is %s, which the ground hides", got)
	}
}

// Author styles win over the boards.
func TestRestyleKeepsAnExplicitFillAndTextColour(t *testing.T) {
	t.Parallel()
	shapes, made, _ := drawing(t, `classes: {own: {style: {fill: "#102030"; font-color: "#abcdef"}}}
a: "One\ntwo" {class: [own; accent]; style: {stroke: "#ff0000"; border-radius: 9; font-size: 24}}
b: {style.fill: transparent}
t: {shape: class; style.fill: "#203040"; +x: int}
a -> b: go {style: {stroke: "#00ff00"; font-color: "#fedcba"; font-size: 20}}
`)
	a := shapes["a"]
	if a.Fill != "#102030" || a.Stroke != "#ff0000" || a.StrokeWidth != lineWidth || a.BorderRadius != 9 {
		t.Errorf("box = %s, %s at %d, radius %d", a.Fill, a.Stroke, a.StrokeWidth, a.BorderRadius)
	}
	if crust := shapes["a"+crustSuffix].Fill; crust == boxCrust || crust == accentCrust || crust == a.Fill {
		t.Errorf("crust = %s, want a darker #102030", crust)
	}
	name, detail := shapes["a"+nameSuffix], shapes["a"+detailSuffix]
	if name.Color != "#abcdef" || detail.Color != "#abcdef" || name.FontSize != 24 || detail.FontSize != 21 {
		t.Errorf("text = %s at %d over %s at %d", name.Color, name.FontSize, detail.Color, detail.FontSize)
	}
	if _, found := shapes["b"+crustSuffix]; found {
		t.Error("a see-through box shows a crust")
	}
	if got := shapes["t"].Fill; got != "#203040" {
		t.Errorf("the class header is %s", got)
	}
	edge := made.Connections[0]
	if edge.Stroke != "#00ff00" || edge.Color != "#fedcba" || edge.FontSize != 20 {
		t.Errorf("edge = %s, %s at %d", edge.Stroke, edge.Color, edge.FontSize)
	}
}

// Pale text on a pale fill is unreadable, and older documents have those fills.
func TestRestyleDarkensTextOnALightFill(t *testing.T) {
	t.Parallel()
	shapes, _, _ := drawing(t, `green: {style.fill: "#a6da95"}
named: "One\ntwo" {style.fill: Pink}
gradient: {style.fill: "linear-gradient(#8aadf4, #a6da95)"}
dark: {style.fill: "#1e2030"}
person: {shape: person; style.fill: "#a6da95"}
group: {style.fill: "#a6da95"; label.near: top-left; inner}
table: {shape: sql_table; a: int; style.stroke: "#eeeeee"}
`)
	if got := shapes["table"].NeutralAccentColor; got != accentName {
		t.Errorf("column types on a light body are %s", got)
	}
	for id, want := range map[string]string{
		"green": accentName, "named" + nameSuffix: accentName, "named" + detailSuffix: accentName,
		"gradient": accentName, "dark": boxName, "person": boxName, "group": accentName,
	} {
		if got := shapes[id].Color; got != want {
			t.Errorf("%s has %s text, want %s", id, got, want)
		}
	}
}

// d2 sizes boxes in the fonts it is given. A label measured in one face and
// drawn in another runs over the edge.
func TestRestyleFitsEveryLabelInItsBox(t *testing.T) {
	t.Parallel()
	var seen atomic.Int64
	c := corpus()
	t.Run("corpus", func(t *testing.T) {
		for _, name := range slices.Sorted(maps.Keys(c)) {
			source := c[name]
			if strings.Contains(source, "|md") {
				continue
			}
			t.Run(name, func(t *testing.T) {
				t.Parallel()
				_, made, measure := drawing(t, source+"\nwide: \"MMMMWWWW\\nmmmmmmmmmmwwww\"\n")
				boxes := make(map[string]d2target.Shape)
				for _, shape := range made.Shapes {
					boxes[shape.ID] = shape
				}
				for _, shape := range made.Shapes {
					if shape.Label == "" || shape.Language != "" || shape.Class.Fields != nil ||
						label.FromString(shape.LabelPosition).IsOutside() || label.FromString(shape.LabelPosition).IsBorder() {
						continue
					}
					text := shape.Text
					measure.text(&text)
					box := shape
					if owner, found := boxes[strings.TrimSuffix(strings.TrimSuffix(shape.ID, nameSuffix), detailSuffix)]; found {
						box = owner
					}
					if text.LabelWidth > box.Width || text.LabelHeight > box.Height {
						t.Errorf("%s: %q is %dx%d in a %dx%d box", name, shape.Label,
							text.LabelWidth, text.LabelHeight, box.Width, box.Height)
					}
					// The lines lifted off a box are placed by hand, so check where they landed.
					if shape.Pos.X < box.Pos.X || shape.Pos.X+shape.Width > box.Pos.X+box.Width ||
						shape.Pos.Y < box.Pos.Y || shape.Pos.Y+shape.Height > box.Pos.Y+box.Height {
						t.Errorf("%s: %q lies outside its box", name, shape.Label)
					}
					seen.Add(1)
				}
			})
		}
	})
	if got := seen.Load(); got < 40 {
		t.Errorf("only %d labels were checked", got)
	}
}

// Actors with a note or a span under them have children, as containers do.
func TestRestyleDrawsActorsAsBoxesAndTheRestFlat(t *testing.T) {
	t.Parallel()
	shapes, _, _ := drawing(t, `shape: sequence_diagram
a -> b: hello
a."a note"
again: {
  a -> b: twice
}
own: {
  class: accent
  style.fill: "#a6da95"
  a -> b: thrice
}
b.span -> a: back
`)
	for _, id := range []string{"a", "b"} {
		if _, found := shapes[id+crustSuffix]; !found || shapes[id].Fill != boxFill || !shapes[id].Bold {
			t.Errorf("%s is not drawn as a box", id)
		}
	}
	if again := shapes["again"]; again.Blend || again.Fill != groupFill || again.LabelFill != groupLabelFill {
		t.Errorf("group = %s, blend %t, label on %s", again.Fill, again.Blend, again.LabelFill)
	}
	if own := shapes["own"]; own.Blend || own.Fill != "#a6da9580" || own.LabelFill != "#a6da95" || own.Stroke != accentFill {
		t.Errorf("styled group = %s, blend %t, label on %s, outline %s", own.Fill, own.Blend, own.LabelFill, own.Stroke)
	}
	for _, id := range []string{`a.a note`, "again", "b.span"} {
		shape, found := shapes[id]
		if _, crusted := shapes[id+crustSuffix]; !found || crusted || shape.StrokeWidth != 0 {
			t.Errorf("%s is missing or not flat", id)
		}
	}
}

// d2 paints a class header and its field names from one field.
func TestRestyleDarkensHeadersAndPicksDarkCode(t *testing.T) {
	t.Parallel()
	svg := rendered(t, renderer(t, 0), "p: {shape: class; +x: int}\nc: |go\n  a := 1\n|\n")
	if !strings.Contains(svg, `fill="`+boxDetail+`" class="class_header"`) &&
		!strings.Contains(svg, `class="class_header" fill="`+boxDetail+`"`) {
		t.Error("the header no longer carries the fill the style rule matches")
	}
	at := strings.LastIndex(svg, ".light-code{display: block}")
	for _, rule := range []string{
		`.class_header[fill="` + boxDetail + `"]{fill:` + raisedFill + `}`,
		".light-code{display:none}", ".dark-code{display:block}",
		"." + passThroughClass + "{pointer-events:none}",
	} {
		if at < 0 || strings.LastIndex(svg, rule) < at {
			t.Errorf("%s does not follow d2's own rules", rule)
		}
	}
}

// d2 writes a formula in its box's outline colour, which matches the box.
func TestRestyleKeepsAFormulaReadableInABox(t *testing.T) {
	t.Parallel()
	shapes, _, _ := drawing(t, `square: |latex x^2 | {shape: square}
lid: |latex x^2 | {shape: cylinder}
deep: |latex x^2 | {shape: square; style.3d: true}
dashed: |latex x^2 | {shape: circle; style.stroke-dash: 3}
accent: |latex x^2 | {shape: queue; class: accent}
own: |latex x^2 | {shape: circle; style.stroke: "#ff0000"}
`)
	for id, want := range map[string]string{
		"square": boxName, "lid": boxName, "deep": boxName, "dashed": boxName,
		"accent": accentName, "own": "#ff0000",
	} {
		if got := shapes[id].Stroke; got != want {
			t.Errorf("the formula in %s is %s, want %s", id, got, want)
		}
	}
	if got := shapes["square"].StrokeWidth; got != 0 {
		t.Errorf("the square gained a %d-wide outline", got)
	}
}

// Wider gaps or a smaller scale shrink the text in a pane or on a slide.
func TestRestyleKeepsTheAgreedSpacingAndScale(t *testing.T) {
	t.Parallel()
	shapes, made, _ := drawing(t, "a\nb\nbox: Container {c}\nc1 -> c2: a long label\n")
	a, b := shapes["a"], shapes["b"]
	if gap := b.Pos.X - a.Pos.X - a.Width; gap != nodeGap || nodeGap != 40 {
		t.Errorf("boxes sit %d apart, want 40", gap)
	}
	apart := func(style string) int {
		boxes, _, _ := drawing(t, "direction: right\na -> b: a rather long label "+style)
		return boxes["b"].Pos.X - boxes["a"].Pos.X - boxes["a"].Width
	}
	if ours, larger := apart(""), apart("{style.font-size: 16}"); ours >= larger {
		t.Errorf("a label reserves %d units, as much as the %d of a larger one", ours, larger)
	}
	if edge := made.Connections[0]; edge.FontSize != 14 || edge.LabelHeight >= 20 {
		t.Errorf("the edge label is %d high at %d", edge.LabelHeight, edge.FontSize)
	}
	if box := shapes["box"]; box.FontSize != 16 || box.LabelHeight < 30 {
		t.Errorf("the container label is %d in %d units", box.FontSize, box.LabelHeight)
	}
	if *made.FontFamily != textFamily || *made.MonoFontFamily != monoFamily {
		t.Errorf("drawn in %s and %s", *made.FontFamily, *made.MonoFontFamily)
	}
	svg := rendered(t, renderer(t, 0), "a: {width: 160; height: 160}\n")
	if !strings.Contains(svg, `viewBox="0 0 200 200" width="175" height="175"`) {
		t.Errorf("the drawing is not at 0.875: %s", svg[:200])
	}
}

// d2 counts each part of a joined emoji, which cuts a hole in the line around a
// label, and it allows a lone one less than the font needs.
func TestRestyleGivesWideCharactersTheRoomTheyTake(t *testing.T) {
	t.Parallel()
	_, _, measure := drawing(t, "a")
	wide := func(text string) int {
		return measure.size(d2target.MText{Text: text, FontSize: 16}, false).Width
	}
	for text, want := range map[string]int{
		"🚀": 20, "👨‍👩‍👧": 20, "👍🏽": 20, "🇪🇸": 20, "❤️": 20, "1️⃣": 20,
		"🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀": 200, "服务器": 48, "한국": 32, "ab\n服务器": 48,
		"你好，世界。": 96, "中\r\n文": 16, "\n服\n\n": 16, "✅": 20,
	} {
		if got := wide(text); got < want || got > want+2 {
			t.Errorf("%q takes %d, want %d", text, got, want)
		}
	}
	if got, words := wide("🚀 Ship"), wide("Ship"); got < words+22 || got > words+28 {
		t.Errorf("the emoji and its space take %d", got-words)
	}
	if plain := measure.size(d2target.MText{Text: "Order →", FontSize: 16}, false); plain.Width > 70 {
		t.Errorf("plain text takes %d", plain.Width)
	}

	shapes, _, _ := drawing(t, "a: \"🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀🚀\\n服务器数据库\"\nb: 👨‍👩‍👧\na -> b: 失败\n")
	for _, id := range []string{"a" + nameSuffix, "a" + detailSuffix} {
		text, box := shapes[id], shapes["a"]
		if text.Pos.X < box.Pos.X || text.Pos.X+text.Width > box.Pos.X+box.Width {
			t.Errorf("%q runs out of its box", text.Label)
		}
	}
}
