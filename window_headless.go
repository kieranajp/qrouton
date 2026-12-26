//go:build headless

package main

import "github.com/urfave/cli/v2"

const (
	hasWindow = false

	appDescription = "This build has no window. qrouton possess leaves a daemon running on this machine."
)

func configureDesktop(*cli.App)      {}
func openDesktop(*cli.Context) error { return errNoWindow }

func (workbenchPorts) window() error { return errNoWindow }
