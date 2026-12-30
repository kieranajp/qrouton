// Package core is the workbench without a display: what runs sessions, and the
// one interface through which it reaches the machine the human sits at.
package core

// Client is the core's only way to touch a window or run a local tool. A call
// the client cannot make returns an error matching ErrUnavailable.
type Client interface {
	WorkbenchClient
	FileClient
}

// WorkbenchClient receives calls the host initiates.
type WorkbenchClient interface {
	Focused() bool
	Raise()
	SessionShown(root string)
	Supports(Capability) bool
	// Chime names the session asking. The sound is the client's own.
	Chime(sessionRoot string)
}

// FileClient belongs to the caller of one operation on a local file.
type FileClient interface {
	Supports(Capability) bool
	Reveal(path string) error
	OpenText(path string) error
	CopyImage(path string) error
	CopyFile(path string) error
}

// Capability names a client call that a client may not support.
type Capability string

const (
	CapabilityReveal    Capability = "reveal"
	CapabilityOpenText  Capability = "openText"
	CapabilityCopyImage Capability = "copyImage"
	CapabilityCopyFile  Capability = "copyFile"
	// CapabilityChooseDirectory is a picker the page opens on its own client;
	// the core only asks whether one exists.
	CapabilityChooseDirectory Capability = "chooseDirectory"
	// CapabilityWindow is Focused, Raise and SessionShown: a window a human watches.
	CapabilityWindow Capability = "window"
	CapabilityChime  Capability = "chime"
	// CapabilityUpdates is a window that shows UpdateState.
	CapabilityUpdates Capability = "updates"
)

// Capabilities is every capability a client may advertise.
var Capabilities = []Capability{CapabilityReveal, CapabilityOpenText, CapabilityCopyImage, CapabilityCopyFile,
	CapabilityChooseDirectory, CapabilityWindow, CapabilityChime, CapabilityUpdates}

// Unsupported is the refusal of a call no client can make.
func (c Capability) Unsupported() error {
	switch c {
	case CapabilityReveal:
		return ErrNoRevealCommand
	case CapabilityOpenText:
		return ErrNoOpenTextCommand
	case CapabilityCopyImage:
		return ErrNoCopyImageCommand
	case CapabilityCopyFile:
		return ErrNoCopyFileCommand
	}
	return ErrUnavailable
}
