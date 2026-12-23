package desktop

// renderer is the seam between the workbench's policy and the toolkit that
// draws it; only the implementation links WebKit.
type renderer interface {
	Open(spec windowSpec) error
	// Retitle renames an open window, which is how the conversation learns the
	// name of a session onboarding chose after it opened.
	Retitle(name, title string)
	// Reload loads an open window's page again.
	Reload(name string)
	// Alert tells the user something no page may be able to show.
	Alert(title, text string)
	Focus(name string)
	Focused(name string) bool
	// Close ends one window without taking the application with it.
	Close(name string)
	// Emit delivers a payload to the pages of every open window; Send delivers
	// one to a single named window's page.
	Emit(event string, payload any)
	Send(name, event string, payload any)
	// Run blocks on the event loop until the application quits.
	Run() error
	Quit()
}

type windowSpec struct {
	Name    string
	Title   string
	URL     string
	Width   int
	Height  int
	Focus   bool
	OnClose func()
}
