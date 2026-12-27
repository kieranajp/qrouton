//go:build !headless

package main

import "github.com/urfave/cli/v2"

// GPUI has no Windows build, so there is no desktop to choose.
func configureDesktop(*cli.App) {}

func openDesktop(c *cli.Context) error { return launchDesktop(c, detachProcess) }
