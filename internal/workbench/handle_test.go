package workbench

import (
	"strings"
	"testing"
)

func TestAHandleOnWindowsPathsHoldsNoDoubledBackslash(t *testing.T) {
	want := Handle{Socket: `\\host\share\1.sock`, SessionRoot: `C:\it's a "b"\c`}
	s := want.Marshal()
	if strings.Contains(s, `\\`) {
		t.Fatalf("handle = %s", s)
	}
	if got, err := ParseHandle(s); err != nil || got != want {
		t.Fatalf("round trip = %+v (%v), want %+v", got, err, want)
	}
}
