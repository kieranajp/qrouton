package core

import (
	"fmt"
	"io"
	"os"

	"github.com/kieranajp/qrouton/internal/atomicfile"
	"github.com/kieranajp/qrouton/internal/kinds"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// answerableWindow is the only kind of tab a user may write a file
// through: a spec the user answers, an audit the user triages or a todo the
// user ticks. It returns the document's kind as well.
func answerableWindow(window *agentWindow) (*documentContent, string, string, error) {
	rendered, ok := window.document()
	path := window.sourcePath()
	if !ok || path == "" {
		return nil, "", "", ErrNotAnswerable
	}
	kind := status.DocumentKind(window.opts.Source)
	switch kind {
	case kinds.Spec.Label(), kinds.Audit.Label(), kinds.Todo.Label():
	default:
		return nil, "", "", ErrNotAnswerable
	}
	return rendered, path, kind, nil
}

// SaveAnswers replaces an answerable document's text when the file still
// hashes to what the client last read, and returns the new hash.
func (w *Windows) SaveAnswers(id, hash, text string) (string, error) {
	w.documents.publish.Lock()
	defer w.documents.publish.Unlock()
	var saved string
	var changed Document
	err := w.with(id, func(window *agentWindow) error {
		rendered, path, _, err := answerableWindow(window)
		if err != nil {
			return err
		}
		file, err := os.Open(path)
		if err != nil {
			return err
		}
		defer file.Close()
		current, err := io.ReadAll(io.LimitReader(file, workbench.DocumentLimit+1))
		if err != nil {
			return err
		}
		if len(current) > workbench.DocumentLimit || len(text) > workbench.DocumentLimit {
			return ErrAnswerTooLarge
		}
		info, err := file.Stat()
		if err != nil {
			return err
		}
		// The client fetches again after a refusal, so it must get the disk's text, not the poll's.
		if contentHash(string(current)) != hash {
			if window.opts.Content != string(current) {
				window.opts.Content = string(current)
				changed = documentFor(window)
			}
			if info.Size() == int64(len(current)) {
				rendered.read.at, rendered.read.size = info.ModTime(), info.Size()
			}
			return fmt.Errorf("%w: %s", ErrDocumentChanged, window.opts.Source)
		}
		if err := atomicfile.Replace(path, []byte(text), info.Mode().Perm()); err != nil {
			return err
		}
		if info, err = os.Stat(path); err == nil && info.Size() == int64(len(text)) {
			rendered.read.at, rendered.read.size = info.ModTime(), info.Size()
		}
		window.opts.Content = text
		changed = documentFor(window)
		saved = changed.Hash
		return nil
	})
	if changed.Hash != "" {
		w.events.WindowContent(id, changed)
	}
	return saved, err
}

// submitted is line pasted whole, then Enter.
func submitted(line string) []byte {
	return []byte(pasteStart + line + pasteEnd + conversationSubmit)
}

func fixedLine(format, source string) []byte {
	return submitted(fmt.Sprintf(format, source))
}

// SendSpecAnswers pastes one fixed line into the spec's conversation and
// submits it. Only the tab's id comes from the client.
func (w *Windows) SendSpecAnswers(id string, send func(string, []byte) error) error {
	return w.sendFixedLine(send, id, kinds.Spec.Label(), specAnswersInFormat)
}

// SendAuditTriage pastes one fixed line into the audit's conversation and
// submits it. Only the tab's id comes from the client.
func (w *Windows) SendAuditTriage(id string, send func(string, []byte) error) error {
	return w.sendFixedLine(send, id, kinds.Audit.Label(), auditTriageInFormat)
}

// SendTodoUpdate pastes one fixed line into the todo's conversation and
// submits it. Only the tab's id comes from the client.
func (w *Windows) SendTodoUpdate(id string, send func(string, []byte) error) error {
	return w.sendFixedLine(send, id, kinds.Todo.Label(), todoUpdatedFormat)
}

func (w *Windows) sendFixedLine(send func(string, []byte) error, id, want, format string) error {
	var owner *SessionState
	var source string
	err := w.with(id, func(window *agentWindow) error {
		_, _, kind, err := answerableWindow(window)
		if err != nil {
			return err
		}
		if kind != want {
			return fmt.Errorf("%w: %s", ErrWrongSend, window.opts.Source)
		}
		owner, source = window.session, window.opts.Source
		return nil
	})
	if err != nil {
		return err
	}
	return send(owner.terminal, fixedLine(format, source))
}
