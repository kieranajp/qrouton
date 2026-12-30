package core

import (
	"bytes"
	"testing"
)

func replayedModes(t *testing.T, writes ...string) string {
	t.Helper()
	stream := newOutputStream(WindowScrollback)
	for _, write := range writes {
		stream.publish([]byte(write), func(Output) {})
	}
	stream.publish(bytes.Repeat([]byte("x"), 300<<10), func(Output) {})
	var modes string
	if err := stream.attach(nil, func(out Output) error {
		if bytes.Contains(out.Data, []byte("\x1b")) {
			t.Fatal("the ring still holds the sequence, so the replay proves nothing")
		}
		modes = out.Modes
		return nil
	}); err != nil {
		t.Fatal(err)
	}
	return modes
}

// Catches a replay that forgets a mode set before the oldest byte it holds, or
// brings back one the program has since turned off.
func TestModesSurviveOutputThatHasLeftTheRing(t *testing.T) {
	t.Parallel()
	for _, tc := range []struct {
		name   string
		writes []string
		want   string
	}{
		{"set once", []string{"\x1b[?2004h"}, "\x1b[?2004h"},
		{"turned off", []string{"\x1b[?2004h", "\x1b[?2004l"}, ""},
		{"split between reads", []string{"\x1b[?20", "04h"}, "\x1b[?2004h"},
		{"several at once", []string{"\x1b[?1003;1006;1;1004h"}, "\x1b[?1h\x1b[?1004h\x1b[?1003h\x1b[?1006h"},
		{"not kept", []string{"\x1b[?25h\x1b[4h\x1b[?2004$p"}, ""},
		{"full reset", []string{"\x1b[?2004h\x1bc"}, ""},
		{"soft reset", []string{"\x1b[?2004h\x1b[!p"}, ""},
		{"any mouse reset ends them all", []string{"\x1b[?1000h\x1b[?1003h\x1b[?1003l"}, ""},
		{"the oldest mouse report too", []string{"\x1b[?1000h\x1b[?9h"}, "\x1b[?9h"},
		{"the last mouse report wins", []string{"\x1b[?1003h\x1b[?1000h"}, "\x1b[?1000h"},
		{"the last mouse encoding wins", []string{"\x1b[?1006h\x1b[?1016h"}, "\x1b[?1016h"},
		{"any encoding reset ends both", []string{"\x1b[?1006h\x1b[?1016h\x1b[?1006l"}, ""},
		{"soft reset leaves the mouse", []string{"\x1b[?1;1004;2004h\x1b[?1002;1006h\x1b[!p"}, "\x1b[?1002h\x1b[?1006h"},
		{"after a long string", []string{"\x1b]52;c;" + string(bytes.Repeat([]byte("A"), 9000)) + "\x07\x1b[?2004h"}, "\x1b[?2004h"},
	} {
		if got := replayedModes(t, tc.writes...); got != tc.want {
			t.Errorf("%s: modes = %q, want %q", tc.name, got, tc.want)
		}
	}
}
