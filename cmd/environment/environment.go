// Package environment wires the command that the user's shell runs to tell the
// daemon what environment it has.
package environment

import (
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/shellenv"
	"github.com/urfave/cli/v2"
)

var Command = &cli.Command{
	Name:   commandName,
	Usage:  commandUsage,
	Action: func(c *cli.Context) error { return shellenv.Send(c.Args().First()) },
}

// Line is this command as any login shell would take it, short of the socket.
func Line(bin string) string {
	return launch.ShellQuote(bin) + " " + launch.InternalCommand + " " + commandName
}
