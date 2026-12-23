package api

import "os"

// onlyOurs refuses every directory: a mode here says nothing about who else can
// reach it, so the shared socket is not served on Windows.
func onlyOurs(os.FileInfo) bool { return false }
