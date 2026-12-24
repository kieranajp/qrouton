package api

import (
	"slices"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"google.golang.org/protobuf/proto"
)

// maxSizeMarks bounds a terminal's size history however often it is resized
// within one ring of output.
const maxSizeMarks = 1024

// sizeMark is a size the output from offset at on is laid out for. revision is
// the grant that set it.
type sizeMark struct {
	at, revision uint64
	size         *qroutonv1.TerminalSize
}

func (m sizeMark) same(other sizeMark) bool {
	return m.revision == other.revision && proto.Equal(m.size, other.size)
}

// sizeHistory is every size the output still in the ring was written at. The
// hub lock protects it.
type sizeHistory struct {
	marks []sizeMark
	// end is where the output seen so far stops.
	end uint64
}

func (s *sizeHistory) wrote(to uint64) { s.end = max(s.end, to) }

// latest has a nil size before the terminal's first driver.
func (s *sizeHistory) latest() sizeMark {
	if len(s.marks) == 0 {
		return sizeMark{}
	}
	return s.marks[len(s.marks)-1]
}

func (s *sizeHistory) set(next sizeMark) {
	next.at = s.end
	if len(s.marks) > 0 && s.latest().at == next.at {
		s.marks = s.marks[:len(s.marks)-1]
	}
	if next.size != nil && (len(s.marks) == 0 || !s.latest().same(next)) {
		s.marks = append(s.marks, next)
	}
	oldest := s.end - min(s.end, core.WindowScrollback)
	drop := 0
	for drop+1 < len(s.marks) && s.marks[drop+1].at <= oldest {
		drop++
	}
	s.marks = slices.Delete(s.marks, 0, drop)
	if len(s.marks) > maxSizeMarks {
		// The oldest stretch is drawn at the size that followed it.
		s.marks[1].at = s.marks[0].at
		s.marks = slices.Delete(s.marks, 0, 1)
	}
}

// undo takes back the latest mark, whose size the terminal never took, so
// output written since is drawn at previous.
func (s *sizeHistory) undo(previous sizeMark) {
	s.marks = s.marks[:len(s.marks)-1]
	if previous.size != nil && (len(s.marks) == 0 || !s.latest().same(previous)) {
		s.marks = append(s.marks, previous)
	}
}

// within is the size in force at from, then each change after it before to. The
// first is missing when nobody had driven the terminal by from.
func (s *sizeHistory) within(from, to uint64) []sizeMark {
	first, last := 0, 0
	for i, mark := range s.marks {
		if mark.at <= from {
			first = i
		}
		if mark.at <= from || mark.at < to {
			last = i + 1
		}
	}
	return s.marks[first:last]
}

func sizeChanges(marks []sizeMark) []*qroutonv1.TerminalSizeChange {
	var out []*qroutonv1.TerminalSizeChange
	for _, mark := range marks {
		out = append(out, &qroutonv1.TerminalSizeChange{Offset: mark.at, Size: mark.size, Revision: mark.revision})
	}
	return out
}
