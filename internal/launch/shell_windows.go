package launch

import (
	"errors"
	"fmt"
	"io"
	"io/fs"
	"os"
	"os/exec"
	"os/signal"
	"path/filepath"
	"strings"
)

// homeEnvVar is where os.UserHomeDir finds the home directory.
const homeEnvVar = "USERPROFILE"

const (
	commandShellEnvVar  = "ComSpec"
	shellNoLogoFlag     = "-NoLogo"
	treeIndent          = "  "
	treeDirectorySuffix = `\`
)

// powerShells are the shells a tab prefers, newest first.
var powerShells = []string{"pwsh", "powershell"}

// Shell prints the session's tree, then runs the user's shell and exits with its
// code. Windows cannot replace a process, so this one waits beside the shell.
func Shell(dir string) error {
	printShellTree(os.Stdout, dir)
	argv, err := shellArgv()
	if err != nil {
		return err
	}
	// Ctrl+C reaches every process on the console, and is the shell's to answer.
	interrupts := make(chan os.Signal, 1)
	signal.Notify(interrupts, os.Interrupt)
	defer signal.Stop(interrupts)

	cmd := exec.Command(argv[0], argv[1:]...)
	cmd.Dir = dir
	cmd.Stdin, cmd.Stdout, cmd.Stderr = os.Stdin, os.Stdout, os.Stderr
	err = cmd.Run()
	var exit *exec.ExitError
	if errors.As(err, &exit) {
		os.Exit(exit.ExitCode())
	}
	if err != nil {
		return fmt.Errorf("%w: %w", ErrLoginShell, err)
	}
	return nil
}

func shellArgv() ([]string, error) {
	for _, name := range powerShells {
		if path, err := exec.LookPath(name); err == nil {
			return []string{path, shellNoLogoFlag}, nil
		}
	}
	if path := os.Getenv(commandShellEnvVar); path != "" {
		return []string{path}, nil
	}
	return nil, ErrLoginShell
}

// printShellTree lists two levels, as tree -L 2 does; Windows' own tree command
// takes no depth.
func printShellTree(out io.Writer, dir string) {
	_ = filepath.WalkDir(dir, func(path string, entry fs.DirEntry, err error) error {
		if err != nil || path == dir {
			return nil
		}
		if strings.HasPrefix(entry.Name(), ".") {
			if entry.IsDir() {
				return fs.SkipDir
			}
			return nil
		}
		rel, _ := filepath.Rel(dir, path)
		depth := strings.Count(rel, string(filepath.Separator))
		name := entry.Name()
		if entry.IsDir() {
			name += treeDirectorySuffix
		}
		fmt.Fprintln(out, strings.Repeat(treeIndent, depth)+name)
		if entry.IsDir() && depth == 1 {
			return fs.SkipDir
		}
		return nil
	})
}
