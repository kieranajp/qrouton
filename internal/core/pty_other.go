//go:build !linux && !windows

package core

import "os"

func interruptible(file *os.File) (*os.File, error) { return file, nil }
