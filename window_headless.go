//go:build headless

package main

import "github.com/urfave/cli/v2"

func configureDesktop(*cli.App)      {}
func openDesktop(*cli.Context) error { return errNoWindow }

func (workbenchPorts) window() error { return errNoWindow }
