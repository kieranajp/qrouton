package hostos

// ExeSuffix ends the name of a program.
const ExeSuffix = ".exe"

// privateDirACL inherits nothing and lets in the system and administrators; the
// user is added to it.
const privateDirACL = "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"

const (
	gitBin          = "git"
	gitExecPathFlag = "--exec-path"

	taskkillBin   = "taskkill"
	taskkillTree  = "/T"
	taskkillForce = "/F"
	taskkillPID   = "/PID"
)

// posixToolsDir is where Git for Windows keeps its POSIX tools, under its root.
var posixToolsDir = []string{"usr", "bin"}
