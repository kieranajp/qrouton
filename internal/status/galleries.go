package status

import (
	"errors"
	"fmt"
	"io/fs"
	"os"
	"path"

	"github.com/kieranajp/qrouton/internal/sessionpaths"
	"github.com/kieranajp/qrouton/internal/workbench"
)

// ErrNoSuchGallery is a folder that is not one of a session's galleries, or one with no media.
var ErrNoSuchGallery = errors.New("no such gallery")

// Gallery is the media under one direct subfolder of a session's assets, or the
// files loose beside those subfolders. Folder is session-relative and identifies it.
type Gallery struct {
	Name   string
	Folder string
	Count  int
}

// GalleryName is what a gallery's folder is called in the menu and on its tab.
func GalleryName(folder string) string {
	if folder == sessionpaths.AssetsFolder {
		return unsortedGallery
	}
	return path.Base(folder)
}

// GalleryFiles lists one gallery's media as session-relative paths, in path order.
func GalleryFiles(root, folder string) ([]string, error) {
	missing := fmt.Errorf("%w: %q", ErrNoSuchGallery, folder)
	if folder != sessionpaths.AssetsFolder &&
		(path.Dir(folder) != sessionpaths.AssetsFolder || path.Clean(folder) != folder || ignoredName(path.Base(folder))) {
		return nil, missing
	}
	home, err := openAssets(root)
	if err != nil {
		return nil, missing
	}
	defer home.Close()
	files := galleryFiles(home, folder)
	if len(files) == 0 {
		return nil, missing
	}
	return files, nil
}

// galleries lists the named folders in name order, then the loose files.
func galleries(root string) []Gallery {
	out := []Gallery{}
	home, err := openAssets(root)
	if err != nil {
		return out
	}
	defer home.Close()
	entries, _ := fs.ReadDir(home.FS(), ".")
	var folders []string
	for _, entry := range entries {
		if entry.IsDir() && !ignoredName(entry.Name()) {
			folders = append(folders, path.Join(sessionpaths.AssetsFolder, entry.Name()))
		}
	}
	for _, folder := range append(folders, sessionpaths.AssetsFolder) {
		if count := len(galleryFiles(home, folder)); count > 0 {
			out = append(out, Gallery{Name: GalleryName(folder), Folder: folder, Count: count})
		}
	}
	return out
}

// openAssets opens the assets folder, which must not itself be a link.
func openAssets(root string) (*os.Root, error) {
	thoughts, err := os.OpenRoot(sessionpaths.ThoughtsLink(root))
	if err != nil {
		return nil, err
	}
	defer thoughts.Close()
	name := path.Base(sessionpaths.AssetsFolder)
	if info, err := thoughts.Lstat(name); err != nil || !info.IsDir() {
		return nil, ErrNoSuchGallery
	}
	return thoughts.OpenRoot(name)
}

// galleryFiles walks a subfolder to any depth, and only the top level of the assets folder itself.
func galleryFiles(home *os.Root, folder string) []string {
	var files []string
	loose := folder == sessionpaths.AssetsFolder
	top := "."
	if !loose {
		top = path.Base(folder)
	}
	if info, err := home.Lstat(top); err != nil || !info.IsDir() {
		return nil
	}
	_ = fs.WalkDir(home.FS(), top, func(name string, entry fs.DirEntry, err error) error {
		if err != nil {
			return nil
		}
		if name != top && (ignoredName(entry.Name()) || loose && entry.IsDir()) {
			return skipEntry(entry)
		}
		if _, ok := workbench.AssetMedia(entry.Name()); ok && entry.Type().IsRegular() {
			files = append(files, path.Join(sessionpaths.AssetsFolder, name))
		}
		return nil
	})
	return files
}
