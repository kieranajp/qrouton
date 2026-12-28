package prompts

import (
	"errors"
	"fmt"
)

// Errors loading or rendering a prompt. Each means a prompt source is malformed,
// which is a bug in prompts/ rather than anything a user did.
var (
	ErrInvalidPromptID   = errors.New("invalid prompt id")
	ErrUnsupportedPrompt = errors.New("unsupported prompt id")
	ErrNoTemplate        = errors.New("no template for artefact kind")

	ErrNoFrontmatter           = errors.New("agent prompt has no frontmatter")
	ErrUnterminatedFrontmatter = errors.New("agent prompt has unterminated frontmatter")
	ErrIncompleteAgentPrompt   = errors.New("agent prompt requires name and description")
	ErrInvalidAgentFrontmatter = errors.New("agent prompt frontmatter is not valid YAML")

	// ErrUserOwnedAsset means a discovery file at the session root is not one
	// qrouton stamped, so overwriting it would destroy the user's own work.
	ErrUserOwnedAsset = errors.New("refusing to replace user-owned asset")

	// ErrNotSessionDirectory means a session-private directory is a link or a
	// file. A link would send prompts or scratch work outside the session.
	ErrNotSessionDirectory = errors.New("session-private path is not a real directory")
)

func notSessionDirectory(path string) error {
	return fmt.Errorf("%w: move or remove %s, then launch again", ErrNotSessionDirectory, path)
}
