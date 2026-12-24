package desktop

import "golang.org/x/sys/windows"

var messageBeep = windows.NewLazySystemDLL("user32.dll").NewProc("MessageBeep")

// chime plays the sound the user's scheme gives a default message, since the
// script it is handed knows only the Unixes.
func chime([]string) { _, _, _ = messageBeep.Call(0) }
