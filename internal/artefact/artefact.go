// Package artefact creates the research, spec, plan, audit and todo documents a
// session keeps under thoughts/shared, naming and stamping them so agents do not.
package artefact

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"time"

	"go.yaml.in/yaml/v3"

	"github.com/kieranajp/qrouton/internal/atomicfile"
	"github.com/kieranajp/qrouton/internal/config"
	"github.com/kieranajp/qrouton/internal/kinds"
	"github.com/kieranajp/qrouton/internal/session"
	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/status"
	"github.com/kieranajp/qrouton/prompts"
)

// Kinds are the kinds with a template.
var Kinds = func() []string {
	var out []string
	for _, k := range kinds.Templated() {
		out = append(out, k.Name)
	}
	return out
}()

// Request asks for the kind's usual skeleton when Sections is nil. An empty list
// is refused.
type Request struct {
	Kind, Title      string
	Sections, Fields []string
}

// Create writes a new artefact of the given kind into the session and returns
// its path relative to the session root.
func Create(sessionRoot, kind, title string, now time.Time) (string, error) {
	return CreateWithTemplates(sessionRoot, Request{Kind: kind, Title: title}, now, prompts.Template)
}

func CreateWithTemplates(sessionRoot string, request Request, now time.Time, templateFor func(string) ([]byte, error)) (string, error) {
	kind, title := request.Kind, request.Title
	if !slices.Contains(Kinds, kind) {
		return "", fmt.Errorf("%w %q: use one of %s", ErrUnknownKind, kind, strings.Join(Kinds, ", "))
	}
	folder, letter, ok := status.KindFiling(kind)
	if !ok {
		return "", fmt.Errorf("%w %q", ErrUnknownKind, kind)
	}
	name, err := templateName(request)
	if err != nil {
		return "", err
	}
	template, err := templateFor(name)
	if err != nil {
		return "", err
	}
	content, err := stamp(sessionRoot, template, request, now)
	if err != nil {
		return "", err
	}
	if request.Sections != nil {
		if problems := status.ReadAudit(string(content)).Problems; len(problems) > 0 {
			return "", fmt.Errorf("%w: %s", ErrAuditNames, strings.Join(problems, problemJoiner))
		}
	}

	boundary, err := thoughtsBoundary(sessionRoot)
	if err != nil {
		return "", err
	}
	dir := filepath.Join(sessionpaths.Thoughts(sessionRoot), folder)
	planned, err := resolvePlanned(dir)
	if err != nil {
		return "", err
	}
	if err := within(boundary, planned); err != nil {
		return "", err
	}
	if err := os.MkdirAll(dir, dirMode); err != nil {
		return "", err
	}
	if dir, err = filepath.EvalSymlinks(dir); err != nil {
		return "", err
	}
	if err := within(boundary, dir); err != nil {
		return "", err
	}
	slug := capSlug(session.Slugify(title))
	if slug == "" {
		slug = untitledSlug
	}
	err = withFolderLock(dir, func() error {
		var err error
		name, err = write(dir, letter, slug, content, now)
		return err
	})
	if err != nil {
		return "", err
	}
	return filepath.Join(sessionpaths.ThoughtsDirName, sessionpaths.SharedDirName, folder, name), nil
}

func templateName(request Request) (string, error) {
	switch {
	case request.Sections == nil && len(request.Fields) > 0:
		return "", ErrFieldsWithoutSections
	case request.Sections == nil:
		return request.Kind, nil
	case request.Kind != kinds.Audit.Name:
		return "", ErrSectionsKind
	case len(request.Sections) == 0:
		return "", ErrNoSections
	}
	return prompts.AuditSectionsTemplate, nil
}

// thoughtsBoundary is the real folder the session's thoughts link points at.
// Nothing created for an artefact may resolve outside it.
func thoughtsBoundary(sessionRoot string) (string, error) {
	link := sessionpaths.ThoughtsLink(sessionRoot)
	if _, err := os.Lstat(link); errors.Is(err, fs.ErrNotExist) {
		return "", fmt.Errorf("%w: %s", ErrNoThoughtsLink, link)
	} else if err != nil {
		return "", err
	}
	return filepath.EvalSymlinks(link)
}

// resolvePlanned resolves the links in the part of a path that exists and
// appends the part that does not.
func resolvePlanned(path string) (string, error) {
	rest := ""
	for current := path; ; {
		resolved, err := filepath.EvalSymlinks(current)
		if err == nil {
			return filepath.Join(resolved, rest), nil
		}
		parent := filepath.Dir(current)
		if !errors.Is(err, fs.ErrNotExist) || parent == current {
			return "", err
		}
		rest = filepath.Join(filepath.Base(current), rest)
		current = parent
	}
}

func within(boundary, path string) error {
	if _, inside := sessionpaths.Within(boundary, path); !inside {
		return fmt.Errorf("%w: %s", ErrOutsideThoughts, path)
	}
	return nil
}

var nextNumber = status.NextNumber

// write creates the file under the folder lock, so concurrent creates cannot
// both pick the same number. The exclusive create covers a file a sync tool
// delivers meanwhile.
func write(dir, letter, slug string, content []byte, now time.Time) (string, error) {
	number := nextNumber(dir)
	for range maxNameTries {
		name := fmt.Sprintf(nameFormat, letter, number, now.Format(dateFormat), slug)
		f, err := os.OpenFile(filepath.Join(dir, name), os.O_WRONLY|os.O_CREATE|os.O_EXCL, fileMode)
		if errors.Is(err, os.ErrExist) {
			number++
			continue
		}
		if err != nil {
			return "", err
		}
		_, werr := f.Write(content)
		if cerr := f.Close(); werr == nil {
			werr = cerr
		}
		return name, werr
	}
	return "", ErrNumberTaken
}

// withFolderLock serialises writers to one folder across processes. The lock
// file lives in the cache directory, so it never lands in a synced folder.
func withFolderLock(dir string, fn func() error) error {
	if resolved, err := filepath.EvalSymlinks(dir); err == nil {
		dir = resolved
	}
	locks := filepath.Join(filepath.Dir(config.CachePath()), lockDirName)
	if err := os.MkdirAll(locks, dirMode); err != nil {
		return err
	}
	sum := sha256.Sum256([]byte(dir))
	return atomicfile.WithLock(filepath.Join(locks, hex.EncodeToString(sum[:8])+lockSuffix), fileMode, fn)
}

// capSlug shortens a slug to slugLimit characters, cutting at a hyphen.
func capSlug(slug string) string {
	if len(slug) <= slugLimit {
		return slug
	}
	cut := slug[:slugLimit]
	if slug[slugLimit] != '-' {
		if i := strings.LastIndex(cut, "-"); i > 0 {
			cut = cut[:i]
		}
	}
	return strings.TrimRight(cut, "-")
}

// stamp turns a template into a document: the stamped keys first, then any the
// template adds of its own, then the body with the title filled in.
func stamp(sessionRoot string, template []byte, request Request, now time.Time) ([]byte, error) {
	text := strings.ReplaceAll(string(template), "\r\n", "\n")
	rest, ok := strings.CutPrefix(text, frontmatterBar)
	if !ok {
		return nil, ErrBadTemplate
	}
	head, body, ok := strings.Cut(rest, "\n"+frontmatterBar)
	if !ok {
		return nil, ErrBadTemplate
	}
	var extra yaml.Node
	if err := yaml.Unmarshal([]byte(head), &extra); err != nil {
		return nil, err
	}

	slug := filepath.Base(sessionRoot)
	revisions := yaml.Node{Kind: yaml.MappingNode}
	if m, err := session.Load(sessionRoot); err == nil {
		slug = m.Slug
		for _, repo := range m.Repos {
			if sha := revisionOf(sessionRoot, repo); sha != "" {
				revisions.Content = append(revisions.Content, scalar(fmt.Sprintf(repoKeyFormat, repo.Org, repo.Name)), scalar(sha))
			}
		}
	}

	doc := yaml.Node{Kind: yaml.MappingNode}
	add := func(key string, value *yaml.Node) { doc.Content = append(doc.Content, scalar(key), value) }
	add(kindKey, scalar(request.Kind))
	add(titleKey, scalar(request.Title))
	add(authorKey, scalar(author()))
	add(createdKey, scalar(now.Format(time.RFC3339)))
	add(sessionKey, scalar(slug))
	add(revisionsKey, &revisions)
	if len(extra.Content) > 0 {
		pairs := extra.Content[0].Content
		for i := 0; i+1 < len(pairs); i += 2 {
			switch pairs[i].Value {
			case kindKey, titleKey:
				continue
			case sectionsKey:
				pairs[i+1] = list(request.Sections)
			case fieldsKey:
				if len(request.Fields) == 0 {
					continue
				}
				pairs[i+1] = list(request.Fields)
			}
			doc.Content = append(doc.Content, pairs[i], pairs[i+1])
		}
	}

	out, err := yaml.Marshal(&doc)
	if err != nil {
		return nil, err
	}
	var buf bytes.Buffer
	buf.WriteString(frontmatterBar)
	buf.Write(out)
	buf.WriteString(frontmatterBar)
	buf.WriteString(strings.NewReplacer(titlePlaceholder, request.Title, sectionsPlaceholder, sectionSkeleton(request.Sections)).Replace(body))
	return buf.Bytes(), nil
}

// headingEscapes keeps a name such as __init__.py from reading as formatting.
var headingEscapes = strings.NewReplacer(
	`\`, `\\`, "`", "\\`", `*`, `\*`, `_`, `\_`, `[`, `\[`, `]`, `\]`,
	`<`, `\<`, `>`, `\>`, `&`, `\&`, `#`, `\#`, `~`, `\~`, `!`, `\!`,
)

func sectionSkeleton(names []string) string {
	sections := make([]string, len(names))
	for i, name := range names {
		sections[i] = fmt.Sprintf(sectionFormat, headingEscapes.Replace(strings.TrimSpace(name)))
	}
	return strings.Join(sections, sectionJoiner)
}

func list(names []string) *yaml.Node {
	node := &yaml.Node{Kind: yaml.SequenceNode, Style: yaml.FlowStyle}
	for _, name := range names {
		node.Content = append(node.Content, scalar(strings.TrimSpace(name)))
	}
	return node
}

func scalar(value string) *yaml.Node {
	return &yaml.Node{Kind: yaml.ScalarNode, Tag: "!!str", Value: value}
}

func revisionOf(sessionRoot string, repo session.ManifestRepo) string {
	if !repo.Role.IsEditing() {
		return repo.Revision
	}
	sha, err := session.HeadRevision(repo.Dir(sessionRoot))
	if err != nil {
		return ""
	}
	return sha
}
