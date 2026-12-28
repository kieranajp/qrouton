package artefact

import "errors"

var (
	ErrUnknownKind     = errors.New("unknown artefact kind")
	ErrNumberTaken     = errors.New("could not find a free artefact number")
	ErrOutsideThoughts = errors.New("artefact folder resolves outside the folder the session thoughts link points at")
	ErrNoThoughtsLink  = errors.New("session has no thoughts link")
	ErrBadTemplate     = errors.New("artefact template has no frontmatter")

	ErrSectionsKind          = errors.New("only an audit can have sections")
	ErrFieldsWithoutSections = errors.New("fields need sections to go with them")
	ErrNoSections            = errors.New("sections is empty: name at least one, or leave it out")
	ErrAuditNames            = errors.New("no audit was created, because its names would not work")
)
