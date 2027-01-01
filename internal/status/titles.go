package status

import (
	"io"
	"io/fs"
	"os"
	"strings"
	"syscall"

	"github.com/kieranajp/qrouton/internal/markdown"
	"go.yaml.in/yaml/v3"
)

const titlePrefixLimit = 16 << 10

type cachedTitle struct {
	info  fs.FileInfo
	title string
	deck  bool
}

type titleScan struct {
	previous, next map[string]cachedTitle
}

// title is empty for a document without one. It also says whether the document is a slide deck.
func (s *titleScan) title(root *os.Root, path, key string, info fs.FileInfo) (string, bool) {
	if old, ok := s.previous[key]; ok && old.info.Size() == info.Size() && old.info.ModTime() == info.ModTime() && os.SameFile(old.info, info) {
		s.next[key] = old
		return old.title, old.deck
	}
	file, err := root.OpenFile(path, os.O_RDONLY|syscall.O_NONBLOCK, 0)
	if err != nil {
		return "", false
	}
	defer file.Close()
	opened, err := file.Stat()
	if err != nil || !opened.Mode().IsRegular() || !os.SameFile(opened, info) {
		return "", false
	}
	prefix, err := io.ReadAll(io.LimitReader(file, titlePrefixLimit))
	if err != nil {
		return "", false
	}
	text := strings.ToValidUTF8(string(prefix), "�")
	read := cachedTitle{opened, documentTitle(text), markdown.Marp(text)}
	s.next[key] = read
	return read.title, read.deck
}

func documentTitle(text string) string {
	if title, ok := markdown.Title(text); ok {
		return title
	}
	front, _, _ := markdown.Split(text)
	var meta struct {
		Title string `yaml:"title"`
	}
	if yaml.Unmarshal([]byte(front), &meta) == nil {
		if title := strings.TrimSpace(meta.Title); title != "" {
			return title
		}
	}
	return ""
}
