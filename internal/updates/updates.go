// Package updates asks GitHub for qrouton's newest release and compares versions.
package updates

import (
	"context"
	"errors"
	"net/http"
	"runtime"
	"slices"
	"strconv"
	"strings"
	"time"

	"github.com/kieranajp/qrouton/internal/github"
	"github.com/kieranajp/qrouton/internal/versionformat"
)

// Interval paces the release check.
const Interval = 6 * time.Hour

const (
	// Endpoint answers with the newest release.
	Endpoint    = github.APIBaseDefault + "/repos/" + github.IssueRepository + "/releases/latest"
	fallbackURL = github.WebBase + "/" + github.IssueRepository + "/releases/latest"
	brewCommand = "brew upgrade --cask qrouton"

	checkTimeout    = 10 * time.Second
	userAgentHeader = "User-Agent"
	userAgentPrefix = "qrouton/"
	darwin          = "darwin"
)

var ErrNotAVersion = errors.New("the newest release is not named after a version")

// Release is a published qrouton. Command installs it, and is empty where only
// the page at URL can.
type Release struct {
	Version string
	URL     string
	Command string
}

// Newer asks endpoint for the newest release and reports whether it outdates
// current. An error says nothing either way.
func Newer(ctx context.Context, client *http.Client, endpoint, current string) (Release, bool, error) {
	release, err := Latest(ctx, client, endpoint, current)
	if err != nil || !release.Outdates(current) {
		return Release{}, false, err
	}
	return release, true, nil
}

// Outdates reports whether r is newer than version.
func (r Release) Outdates(version string) bool { return newer(r.Version, version) }

// Latest asks endpoint for the newest release, on behalf of current.
func Latest(ctx context.Context, client *http.Client, endpoint, current string) (Release, error) {
	ctx, cancel := context.WithTimeout(ctx, checkTimeout)
	defer cancel()
	var latest struct {
		TagName string `json:"tag_name"`
		URL     string `json:"html_url"`
	}
	headers := http.Header{userAgentHeader: {userAgentPrefix + current}}
	if _, _, err := github.GetJSON(ctx, client, endpoint, "", headers, &latest); err != nil {
		return Release{}, err
	}
	if _, ok := parseVersion(latest.TagName); !ok {
		return Release{}, ErrNotAVersion
	}
	release := Release{Version: strings.TrimPrefix(latest.TagName, "v"), URL: latest.URL, Command: command(runtime.GOOS)}
	if release.URL == "" {
		release.URL = fallbackURL
	}
	return release, nil
}

func command(goos string) string {
	if goos == darwin {
		return brewCommand
	}
	return ""
}

// parseVersion accepts what the package scripts accept, after a leading v is
// stripped: one to three dot-separated numeric parts, padded with zeros.
func parseVersion(raw string) ([3]int, bool) {
	trimmed := strings.TrimPrefix(raw, "v")
	if !versionformat.Valid(trimmed) {
		return [3]int{}, false
	}
	var out [3]int
	for i, part := range strings.Split(trimmed, ".") {
		out[i], _ = strconv.Atoi(part)
	}
	return out, true
}

// newer reports whether latest outdates current. A latest that fails to parse
// never counts as newer. A current that fails to parse is older than any
// latest that parses.
func newer(latest, current string) bool {
	latestVersion, ok := parseVersion(latest)
	if !ok {
		return false
	}
	currentVersion, ok := parseVersion(current)
	if !ok {
		return true
	}
	return slices.Compare(latestVersion[:], currentVersion[:]) > 0
}
