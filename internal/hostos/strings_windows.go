package hostos

const (
	gitBin          = "git"
	gitExecPathFlag = "--exec-path"
	exeSuffix       = ".exe"

	taskkillBin   = "taskkill"
	taskkillTree  = "/T"
	taskkillForce = "/F"
	taskkillPID   = "/PID"
)

// posixToolsDir is where Git for Windows keeps its POSIX tools, under its root.
var posixToolsDir = []string{"usr", "bin"}
