//go:build !windows

package api

import (
	"os"
	"syscall"
)

func onlyOurs(dir os.FileInfo) bool {
	return dir.Mode().Perm()&0o077 == 0 && dir.Sys().(*syscall.Stat_t).Uid == uint32(os.Getuid())
}
