// Package hosts reads and edits the list of machines connected to from here, for
// a window that has no daemon to ask.
package hosts

import (
	"encoding/json"

	"github.com/kieranajp/qrouton/internal/config"
	"github.com/urfave/cli/v2"
)

// Command prints the list as JSON, most recent first, after any change to it.
var Command = &cli.Command{
	Name:  commandName,
	Usage: commandUsage,
	Flags: []cli.Flag{&cli.StringFlag{Name: forgetFlag, Usage: forgetUsage}},
	Action: func(c *cli.Context) error {
		if c.NArg() != 0 {
			return errArguments
		}
		if c.IsSet(forgetFlag) {
			if err := config.ForgetHost(c.String(forgetFlag)); err != nil {
				return err
			}
		}
		return json.NewEncoder(c.App.Writer).Encode(append([]string{}, config.RecentHosts()...))
	},
}
