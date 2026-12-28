package link

import "golang.org/x/sys/unix"

const (
	readTermios  = unix.TCGETS
	flushTermios = unix.TCSETSF
)
