package link

import "golang.org/x/sys/unix"

const (
	readTermios  = unix.TIOCGETA
	flushTermios = unix.TIOCSETAF
)
