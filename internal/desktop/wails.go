package desktop

import (
	"io/fs"
	"runtime"
	"sync"
	"sync/atomic"

	"github.com/wailsapp/wails/v3/pkg/application"
	"github.com/wailsapp/wails/v3/pkg/events"
)

type wailsRenderer struct {
	app     *application.App
	running atomic.Bool

	mu sync.Mutex
	// pages is the URL each window opened at, by window name.
	pages map[string]string
	// waiting holds alerts raised before there is a loop to show them.
	waiting []func()
}

func newWailsRenderer(assets fs.FS, icon []byte, uiScale func() int, decks deckOpener, galleries ...galleryOpener) *wailsRenderer {
	r := &wailsRenderer{pages: map[string]string{}}
	r.app = application.New(application.Options{
		Name:        applicationName,
		Description: applicationDescription,
		Icon:        icon,
		Assets:      application.AssetOptions{Handler: assetHandler(assets, uiScale, decks, galleries...)},
		Mac:         application.MacOptions{ApplicationShouldTerminateAfterLastWindowClosed: true},
	})
	if runtime.GOOS == "darwin" {
		r.app.Menu.Set(applicationMenu())
	}
	r.app.Event.OnApplicationEvent(events.Common.ApplicationStarted, func(*application.ApplicationEvent) {
		r.running.Store(true)
		r.mu.Lock()
		waiting := r.waiting
		r.waiting = nil
		r.mu.Unlock()
		for _, show := range waiting {
			go show()
		}
	})
	return r
}

// applicationMenu is the macOS default without its zoom items, which magnify
// the webview on top of the UI scale.
func applicationMenu() *application.Menu {
	menu := application.NewMenu()
	menu.AddRole(application.AppMenu)
	menu.AddRole(application.FileMenu)
	menu.AddRole(application.EditMenu)
	view := menu.AddSubmenu(viewMenuLabel)
	view.AddRole(application.Reload)
	view.AddRole(application.ForceReload)
	view.AddSeparator()
	view.AddRole(application.ToggleFullscreen)
	menu.AddRole(application.WindowMenu)
	menu.AddRole(application.HelpMenu)
	return menu
}

func (r *wailsRenderer) register(service application.Service) {
	r.app.RegisterService(service)
}

func (r *wailsRenderer) Open(spec windowSpec) error {
	r.mu.Lock()
	r.pages[spec.Name] = spec.URL
	r.mu.Unlock()
	r.onMain(func() {
		window := r.app.Window.NewWithOptions(application.WebviewWindowOptions{
			Name:   spec.Name,
			Title:  spec.Title,
			URL:    spec.URL,
			Width:  spec.Width,
			Height: spec.Height,
			// The frontend draws the titlebar, so macOS must not draw one too:
			// the lights float over the band the session paints.
			Mac: application.MacWindow{
				TitleBar:   application.MacTitleBarHidden,
				Appearance: application.NSAppearanceNameDarkAqua,
			},
		})
		if spec.OnClose != nil {
			window.OnWindowEvent(events.Common.WindowClosing, func(*application.WindowEvent) { spec.OnClose() })
		}
		window.Show()
		if !spec.Focus {
			if conversation, ok := r.app.Window.Get(mainWindowName); ok {
				conversation.Focus()
			}
		}
	})
	return nil
}

func (r *wailsRenderer) Retitle(name, title string) {
	r.onMain(func() {
		if window, ok := r.app.Window.Get(name); ok {
			window.SetTitle(title)
		}
	})
}

// Reload navigates to the URL the window opened at. On Linux, Wails' own reload
// requests an empty path, and the webview shows the asset server's redirect.
func (r *wailsRenderer) Reload(name string) {
	r.mu.Lock()
	page := r.pages[name]
	r.mu.Unlock()
	r.onMain(func() {
		if window, ok := r.app.Window.Get(name); ok {
			window.SetURL(page)
		}
	})
}

// Alert returns at once: macOS holds the main thread until the user answers.
func (r *wailsRenderer) Alert(title, text string) {
	show := func() { r.app.Dialog.Warning().SetTitle(title).SetMessage(text).Show() }
	r.mu.Lock()
	defer r.mu.Unlock()
	if !r.running.Load() {
		r.waiting = append(r.waiting, show)
		return
	}
	go show()
}

func (r *wailsRenderer) Focus(name string) {
	r.onMain(func() {
		if window, ok := r.app.Window.Get(name); ok {
			window.Focus()
		}
	})
}

// Focused must not go through onMain: IsFocused marshals to the main thread itself.
func (r *wailsRenderer) Focused(name string) bool {
	if !r.running.Load() {
		return false
	}
	window, ok := r.app.Window.Get(name)
	return ok && window.IsFocused()
}

func (r *wailsRenderer) Close(name string) {
	r.onMain(func() {
		if window, ok := r.app.Window.Get(name); ok {
			window.Close()
		}
	})
}

func (r *wailsRenderer) Emit(event string, payload any) {
	r.app.Event.Emit(event, payload)
}

// Send reaches one window. EmitEvent is not the narrower call despite its
// receiver: it stamps a sender and re-enters the same broadcast the application
// emitter uses.
func (r *wailsRenderer) Send(name, event string, payload any) {
	r.onMain(func() {
		if window, ok := r.app.Window.Get(name); ok {
			window.DispatchWailsEvent(&application.CustomEvent{Name: event, Data: payload})
		}
	})
}

func (r *wailsRenderer) Run() error { return r.app.Run() }

func (r *wailsRenderer) Quit() { r.app.Quit() }

// chooseDirectory prompts for a directory, answering "" on a cancel.
// PromptForSingleSelection marshals to the main thread itself, so onMain must
// not be layered on top of it.
func (r *wailsRenderer) chooseDirectory(showHidden bool) (string, error) {
	return r.app.Dialog.OpenFile().
		CanChooseDirectories(true).
		CanChooseFiles(false).
		CanCreateDirectories(true).
		ShowHiddenFiles(showHidden).
		PromptForSingleSelection()
}

// onMain runs work on the main thread, which is where window construction has
// to happen. InvokeSync has no loop to marshal onto until the application has
// started, so work queued before then runs inline.
func (r *wailsRenderer) onMain(work func()) {
	if r.running.Load() {
		application.InvokeSync(work)
		return
	}
	work()
}
