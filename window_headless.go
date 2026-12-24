//go:build headless

package main

const hasWindow = false

func (workbenchPorts) window() error { return errNoWindow }
