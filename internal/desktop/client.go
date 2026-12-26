package desktop

import (
	"bytes"
	"os/exec"
	"strings"
	"time"

	"github.com/kieranajp/qrouton/internal/core"
)

// localClient is the machine the workbench runs on: the conversation window
// and the desktop's own tools.
type localClient struct {
	r        renderer
	launcher Launcher
	choose   func(showHidden bool) (string, error)
	// host names the other machine in the title, or is empty.
	host string
}

var _ core.Client = (*localClient)(nil)

func newLocalClient(r renderer, launcher Launcher, choose func(showHidden bool) (string, error)) *localClient {
	return &localClient{r: r, launcher: launcher, choose: choose}
}

// showHost names the machine in the title. Its folders are not in this
// machine's picker.
func (c *localClient) showHost(host string) {
	if c.host = host; host != "" {
		c.choose = nil
	}
}

func (c *localClient) Focused() bool { return c.r.Focused(mainWindowName) }

func (c *localClient) Raise() { c.r.Focus(mainWindowName) }

func (c *localClient) SessionShown(root string) {
	c.r.Retitle(mainWindowName, windowTitle(c.host, root))
}

// Supports asks the launcher with no path, since an argv builder that can do
// the thing builds one whatever the path.
func (c *localClient) Supports(capability core.Capability) bool {
	switch capability {
	case core.CapabilityReveal:
		return len(c.launcher.Reveal("")) > 0
	case core.CapabilityOpenText:
		return len(c.launcher.OpenText("")) > 0
	case core.CapabilityCopyImage:
		return len(c.launcher.CopyImage("")) > 0
	case core.CapabilityCopyFile:
		return len(c.launcher.CopyFile("")) > 0
	case core.CapabilityChooseDirectory:
		return c.choose != nil
	case core.CapabilityChime:
		return len(c.launcher.Chime()) > 0
	case core.CapabilityWindow:
		return true
	}
	return false
}

// Reveal shows a directory in the file manager. open(1) hands the request to
// the desktop and exits, so waiting on it costs nothing and turns a bad path
// into an error the page can show.
func (c *localClient) Reveal(path string) error {
	return runLocal(c.launcher.Reveal(path), core.ErrNoRevealCommand)
}

// OpenText answers a failure with what the tool printed, the page's only account
// of it. xdg-open with no desktop environment runs as long as the editor, so an
// opener still running after openTextGrace counts as opened, and the core's
// shutdown never waits on the editor.
func (c *localClient) OpenText(path string) error {
	argv := c.launcher.OpenText(path)
	if len(argv) == 0 {
		return core.ErrNoOpenTextCommand
	}
	var out openerOutput
	cmd := exec.Command(argv[0], argv[1:]...)
	cmd.Stdout, cmd.Stderr = &out, &out
	if err := cmd.Start(); err != nil {
		return &toolFailed{err: err}
	}
	exited := make(chan error, 1)
	go func() { exited <- cmd.Wait() }()
	timer := time.NewTimer(openTextGrace)
	defer timer.Stop()
	select {
	case err := <-exited:
		if err != nil {
			return &toolFailed{output: strings.TrimSpace(out.String()), err: err}
		}
		return nil
	case <-timer.C:
		return nil
	}
}

// openerOutput keeps the start of what an opener prints, since one that stays
// with its editor may write for as long as the editor runs.
type openerOutput struct{ bytes.Buffer }

func (o *openerOutput) Write(p []byte) (int, error) {
	if room := openerOutputLimit - o.Len(); room > 0 {
		o.Buffer.Write(p[:min(len(p), room)])
	}
	return len(p), nil
}

// CopyImage puts a picture on the clipboard. The conversion runs while the
// command does, so waiting on it is what says the clipboard now holds the
// image.
func (c *localClient) CopyImage(path string) error {
	return runLocal(c.launcher.CopyImage(path), core.ErrNoCopyImageCommand)
}

func (c *localClient) CopyFile(path string) error {
	return runLocal(c.launcher.CopyFile(path), core.ErrNoCopyFileCommand)
}

// ChooseDirectory answers "" on a cancel.
func (c *localClient) ChooseDirectory(showHidden bool) (string, error) {
	if c.choose == nil {
		return "", core.ErrNoDirectoryPicker
	}
	return c.choose(showHidden)
}

// Chime runs nothing from the session, whose files its agent can write.
func (c *localClient) Chime(string) {
	argv := c.launcher.Chime()
	if len(argv) == 0 {
		return
	}
	cmd := exec.Command(argv[0], argv[1:]...)
	if err := cmd.Start(); err != nil {
		return
	}
	go func() { _ = cmd.Wait() }()
}

func runLocal(argv []string, unavailable error) error {
	if len(argv) == 0 {
		return unavailable
	}
	return exec.Command(argv[0], argv[1:]...).Run()
}

type toolFailed struct {
	output string
	err    error
}

func (e *toolFailed) Error() string { return e.output }

func (e *toolFailed) Unwrap() error { return e.err }
