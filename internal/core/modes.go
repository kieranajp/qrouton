package core

import (
	"slices"
	"strconv"
	"strings"

	"github.com/charmbracelet/x/ansi"
)

// keptModes are the private modes a program sets once and relies on after its
// output has left the ring: application cursor keys, mouse reports, focus
// reports and bracketed paste. The widest mouse report comes last, since it wins.
var keptModes = []int{1, 1000, 1002, 1003, 1004, 1006, 2004}

// modeTracker follows a terminal's output, so a sequence may span two writes.
type modeTracker struct {
	parser *ansi.Parser
	set    map[int]bool
}

func newModeTracker() *modeTracker {
	m := &modeTracker{parser: ansi.NewParser(), set: map[int]bool{}}
	// Zero would keep whole strings, such as inline images. Nothing here reads one.
	m.parser.SetDataSize(1)
	m.parser.SetHandler(ansi.Handler{HandleCsi: m.csi, HandleEsc: m.esc})
	return m
}

func (m *modeTracker) write(b []byte) {
	for _, c := range b {
		m.parser.Advance(c)
	}
}

func (m *modeTracker) csi(cmd ansi.Cmd, params ansi.Params) {
	switch {
	case cmd.Final() == 'p' && cmd.Intermediate() == '!':
		clear(m.set)
	case cmd.Prefix() == '?' && cmd.Intermediate() == 0 && (cmd.Final() == 'h' || cmd.Final() == 'l'):
		params.ForEach(0, func(_, mode int, _ bool) {
			if slices.Contains(keptModes, mode) {
				m.set[mode] = cmd.Final() == 'h'
			}
		})
	}
}

func (m *modeTracker) esc(cmd ansi.Cmd) {
	if cmd.Final() == 'c' && cmd.Intermediate() == 0 {
		clear(m.set)
	}
}

// sequence turns the kept modes that are on back on in a terminal just reset.
func (m *modeTracker) sequence() string {
	var out strings.Builder
	for _, mode := range keptModes {
		if m.set[mode] {
			out.WriteString("\x1b[?" + strconv.Itoa(mode) + "h")
		}
	}
	return out.String()
}
