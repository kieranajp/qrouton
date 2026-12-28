package main

import (
	"context"
	"errors"
	"fmt"
	"os"
	"os/signal"
	"slices"
	"syscall"

	"github.com/kieranajp/qrouton/internal/api"
	"github.com/kieranajp/qrouton/internal/launch"
	"github.com/kieranajp/qrouton/internal/link"
	"github.com/kieranajp/qrouton/internal/remote"
	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/mattn/go-isatty"
	"github.com/urfave/cli/v2"
)

var connectCommand = &cli.Command{
	Name:        connectName,
	Usage:       connectUsage,
	ArgsUsage:   connectArgs,
	Description: connectDescription,
	Flags: []cli.Flag{
		&cli.BoolFlag{Name: checkFlag, Usage: connectCheckUsage},
		&cli.BoolFlag{Name: jsonFlag, Hidden: true},
	},
	Action: connect,
}

var linkProcessCommand = &cli.Command{
	Name:   launch.LinkSubcommand,
	Usage:  linkUsage,
	Action: serveLink,
}

// connectExits are for scripts, so a number keeps its meaning.
var connectExits = map[link.Reason]int{
	link.Refused:     3,
	link.HostKey:     3,
	link.NoDaemon:    4,
	link.NotFound:    4,
	link.Version:     5,
	link.Unreachable: 6,
}

const exitOther = 1

func connect(c *cli.Context) error {
	host := c.Args().First()
	switch {
	case c.NArg() > 1:
		return errConnectArgs
	case !remote.Named(host):
		return remote.ErrNoHost
	case c.Bool(checkFlag) && c.Bool(jsonFlag):
		return errConnectMode
	}
	ctx, stop := untilInterrupted(c.Context)
	defer stop()
	err := hold(ctx, c, host)
	var stopped *link.StoppedError
	switch {
	case ctx.Err() != nil && c.Bool(checkFlag):
		return cli.Exit("", exitOther)
	case ctx.Err() != nil:
		return nil
	case errors.As(err, &stopped):
		code, ok := connectExits[stopped.Reason]
		if !ok {
			code = exitOther
		}
		return cli.Exit(stopped.Text, code)
	}
	return err
}

func hold(ctx context.Context, c *cli.Context, host string) error {
	holder, err := link.Join(ctx, host, func(ctx context.Context, files workbench.LinkFiles) error {
		bin, err := os.Executable()
		if err != nil {
			return err
		}
		if err := launch.DetachLink(ctx, bin, host, os.Environ(), files.Status, files.Log); err != nil {
			return fmt.Errorf(linkStartFormat, err)
		}
		return nil
	})
	if err != nil {
		return err
	}
	defer holder.Close()
	if c.Bool(jsonFlag) {
		return link.Pass(ctx, holder, os.Stdin, os.Stdout)
	}
	follower := link.Follower{Host: host, Build: api.Build(version), Check: c.Bool(checkFlag), Out: os.Stdout, Err: os.Stderr}
	if isatty.IsTerminal(os.Stdin.Fd()) && isatty.IsTerminal(os.Stderr.Fd()) {
		follower.Terminal = &link.Terminal{File: os.Stdin}
	}
	return follower.Follow(ctx, holder)
}

func serveLink(c *cli.Context) error {
	if c.NArg() != 1 {
		return errConnectArgs
	}
	ctx, stop := untilInterrupted(c.Context)
	defer stop()
	return link.Serve(ctx, c.Args().First(), api.Build(version))
}

// untilInterrupted leaves ignored signals alone, as nohup and a script's
// background jobs need.
func untilInterrupted(ctx context.Context) (context.Context, context.CancelFunc) {
	signals := slices.DeleteFunc([]os.Signal{syscall.SIGINT, syscall.SIGTERM, syscall.SIGHUP, syscall.SIGQUIT}, signal.Ignored)
	if len(signals) == 0 {
		return context.WithCancel(ctx)
	}
	return signal.NotifyContext(ctx, signals...)
}
