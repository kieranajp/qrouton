//go:build headless

package main

import (
	"context"

	"github.com/urfave/cli/v2"
)

const (
	hasWindow = false

	appDescription = "This build has no window. qrouton possess leaves a daemon running on this machine."
)

func companionAgrees(context.Context) bool { return true }

func configureDesktop(*cli.App)      {}
func openDesktop(*cli.Context) error { return errNoWindow }

func (workbenchPorts) window() error { return errNoWindow }
