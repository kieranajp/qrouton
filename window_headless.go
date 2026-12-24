//go:build headless

package main

const (
	hasWindow = false

	appDescription = "This build has no window. qrouton possess leaves a daemon running on this machine."
)

func (workbenchPorts) window() error { return errNoWindow }
