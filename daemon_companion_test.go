package main

import (
	"os"
	"path/filepath"
	"testing"
)

// Catches an install reported as ready while only one of its programs has arrived.
func TestInstalledPairIsReportedOnlyOnceBothAgree(t *testing.T) {
	host := newInstall(t)
	for _, windowFirst := range []bool{false, true} {
		in := watchStandIn(t, "1.0.0")
		in.write(t, filepath.Join(filepath.Dir(in.bin), windowName), answers("1.0.0"))
		in.seen = readPrograms(in.bin)
		t.Setenv(versionEnvVar, "2.0.0")
		arrivals := []func(){
			func() {
				staged := in.bin + ".new"
				if err := os.Link(host.ports.bin, staged); err != nil {
					t.Fatal(err)
				}
				if err := os.Rename(staged, in.bin); err != nil {
					t.Fatal(err)
				}
			},
			func() { in.write(t, filepath.Join(filepath.Dir(in.bin), windowName), answers("2.0.0")) },
		}
		if windowFirst {
			arrivals[0], arrivals[1] = arrivals[1], arrivals[0]
		}
		arrivals[0]()
		for range 3 {
			in.expect(t, "half an install", "", "")
		}
		arrivals[1]()
		in.expect(t, "the other half arrives", "", "")
		in.expect(t, "both agree", "2.0.0", "")
	}
}

// Catches a pair refused only because a changed checkout names its launcher
// differently, and a desktop that cannot say what it is taken for a match.
func TestInstalledPairComparesTheCommitOfASourceBuild(t *testing.T) {
	host := newInstall(t)
	dir := t.TempDir()
	bin := filepath.Join(dir, appName)
	if err := os.Link(host.ports.bin, bin); err != nil {
		t.Fatal(err)
	}
	in := &installed{runs: filepath.Join(dir, "runs")}
	for body, agrees := range map[string]bool{
		answers("dev"): true, answers("de"): false, answers("2.0.0"): false, answers(""): false,
		"exit 1": false, `echo '{"build":"dev","protocol":1}'`: false,
	} {
		in.write(t, filepath.Join(filepath.Dir(bin), windowName), body)
		answer, err := checkBuild(t.Context(), bin)
		if err != nil || answer.Unfinished == agrees {
			t.Errorf("beside %q the check said %+v, %v", body, answer, err)
		}
	}
}
