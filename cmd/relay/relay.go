// Package relay is what a window on another machine runs here over ssh.
package relay

import (
	"github.com/kieranajp/qrouton/internal/remote"
	"github.com/urfave/cli/v2"
)

var Command = &cli.Command{
	Name:   remote.RelayCommand,
	Usage:  commandUsage,
	Action: func(*cli.Context) error { return remote.Relay() },
}
