package diagram

import (
	"context"
	"strings"
	"testing"
)

const onePixelPNG = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=="

// corpus is every d2 feature that puts a new element or attribute in the output.
func corpus() map[string]string {
	return map[string]string{
		"shapes and an edge": "a -> b: edge\nc\n",

		"every stock shape": `rectangle: {shape: rectangle}
square: {shape: square}
page: {shape: page}
parallelogram: {shape: parallelogram}
document: {shape: document}
cylinder: {shape: cylinder}
queue: {shape: queue}
package: {shape: package}
step: {shape: step}
callout: {shape: callout}
stored_data: {shape: stored_data}
person: {shape: person}
diamond: {shape: diamond}
oval: {shape: oval}
circle: {shape: circle}
hexagon: {shape: hexagon}
cloud: {shape: cloud}
text: {shape: text}
`,

		"a class shape": `Parser: {
  shape: class
  +reader: io.Reader
  -lexer: Lexer
  +parse(source): (Node, error)
  #depth: int
}
`,

		"a sql table": `users: {
  shape: sql_table
  id: int {constraint: primary_key}
  email: varchar {constraint: unique}
  org: int {constraint: foreign_key}
}
orgs: {
  shape: sql_table
  id: int {constraint: primary_key}
}
users.org -> orgs.id
`,

		"an inline image shape": `img: {
  shape: image
  icon: "` + onePixelPNG + `"
}
`,

		"an icon beside a label": `node: Labelled {
  icon: "` + onePixelPNG + `"
  icon.near: top-left
}
`,

		"containers four deep": `a: Outer {
  b: {
    c: {
      d: {
        e: Leaf
      }
    }
  }
}
z -> a.b.c.d.e
a.b -> a.b.c
`,

		"edge styles and arrowheads": `a -> b: dashed {style.stroke-dash: 4}
c -> d: bold {style.bold: true; style.stroke-width: 4}
e -> f: animated {style.animated: true}
g <-> h: both {
  source-arrowhead.shape: diamond
  target-arrowhead: {shape: arrow; style.filled: true}
}
i -> j: {target-arrowhead.shape: cf-many-required}
k -> l: {source-arrowhead: {shape: cf-one; label: 1}}
m -- n: undirected
`,

		"every arrowhead": `a1 -> b1: {target-arrowhead.shape: arrow}
a2 -> b2: {target-arrowhead.shape: triangle}
a4 -> b4: {target-arrowhead.shape: diamond}
a5 -> b5: {target-arrowhead: {shape: diamond; style.filled: true}}
a6 -> b6: {target-arrowhead.shape: circle}
a7 -> b7: {target-arrowhead: {shape: circle; style.filled: true}}
a8 -> b8: {target-arrowhead.shape: cross}
a9 -> b9: {target-arrowhead.shape: box}
a10 -> b10: {target-arrowhead: {shape: box; style.filled: true}}
a12 -> b12: {target-arrowhead.shape: none}
a13 -> b13: {source-arrowhead.shape: cf-one; target-arrowhead.shape: cf-many}
a14 -> b14: {source-arrowhead.shape: cf-one-required; target-arrowhead.shape: cf-many-required}
`,

		"gradient fills": `linear: {style.fill: "linear-gradient(#8aadf4, #a6da95)"}
radial: {style.fill: "radial-gradient(circle, #8aadf4 0%, #a6da95 100%)"}
linear -> radial
`,

		"shape styles": `three: {style: {3d: true; fill: "#8aadf4"}}
many: {style.multiple: true}
shady: {style.shadow: true}
double: {style.double-border: true}
dots: {style.fill-pattern: dots}
lines: {style.fill-pattern: lines}
grain: {style.fill-pattern: grain}
paper: {style.fill-pattern: paper}
round: {style.border-radius: 8}
faint: {style.opacity: 0.4}
dashed: {style.stroke-dash: 3}
typed: Fancy {style: {italic: true; underline: true; bold: true; font-size: 28}}
`,

		"classes and class": `classes: {
  balancer: {
    shape: circle
    style.multiple: true
  }
  unhealthy: {
    style: {
      fill: "#ed8796"
      stroke-dash: 5
    }
  }
}
web: {class: balancer}
db: {class: [balancer; unhealthy]}
web -> db
`,

		"a tooltip and a link": `x: {tooltip: What this box is for}
y: {link: https://example.com}
x -> y: {tooltip: and on an edge}
`,

		"a code block": `impl: |go
  package main

  func main() {
    println("hello")
  }
|
impl -> caller
`,

		"latex": `plus: |latex
  \sum_{i=0}^{n} i^2
|
fraction: |latex
  \frac{\partial f}{\partial x} = \alpha_i x^i + \sqrt{\beta_{ij}}
|
matrix: |latex
  \begin{pmatrix} a & b \\ c & d \end{pmatrix} \times \int_0^\infty e^{-x} dx
|
plus -> fraction -> matrix
`,

		"a sequence diagram": `shape: sequence_diagram
alice: Alice
bob: Bob
service: Service
alice -> bob: request
bob -> service: forward {style.stroke-dash: 3}
service -> bob: ok
bob -> alice: response
alice."a note about the exchange"
group: retries {
  alice -> bob: again
}
`,

		"a grid": `grid-rows: 2
grid-columns: 2
a
b
c
d: {
  e -> f
}
`,

		"a legend": `vars: {
  d2-legend: {
    compute: Compute {style.fill: "#8aadf4"}
    storage: Storage {style.fill: "#a6da95"; style.stroke-dash: 4}
  }
}
web: {style.fill: "#8aadf4"}
disk: {style.fill: "#a6da95"}
web -> disk
`,

		"near": `title: A standalone title {
  near: top-center
  shape: text
  style.font-size: 28
}
legend: bottom right {near: bottom-right; shape: text}
a -> b
`,

		"direction and a long label": "direction: right\nalpha -> beta -> gamma: a considerably longer edge label than usual\n",
	}
}

// Catches a guard that refuses a diagram the window can draw.
func TestTheGuardPassesEveryFeatureD2Draws(t *testing.T) {
	t.Parallel()
	for name, source := range corpus() {
		t.Run(name, func(t *testing.T) {
			t.Parallel()
			r := renderer(t, 0)
			out := r.Render(context.Background(), Fence{Line: 1, Source: source})
			if out.Err != nil {
				t.Fatalf("refused: %v", out.Err)
			}
			if !strings.HasPrefix(out.SVG, "<svg") {
				t.Fatalf("SVG starts with %q", out.SVG[:min(40, len(out.SVG))])
			}
		})
	}
}
