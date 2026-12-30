package main

import "golang.org/x/sys/unix"

// unopened reports whether macOS marked path as downloaded. Running such a program
// can raise a warning that nobody asked for, so it waits until the user opens it.
var unopened = func(path string) bool {
	_, err := unix.Getxattr(path, "com.apple.quarantine", nil)
	return err == nil
}
