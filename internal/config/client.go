package config

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"

	"github.com/kieranajp/qrouton/internal/atomicfile"
)

// clientPath holds what belongs to this machine's window alone. The daemon owns
// config.json, and no daemon sees this file.
func clientPath() string { return filepath.Join(filepath.Dir(Path()), clientFileName) }

// readClient keeps every key, since a later build may have written more.
func readClient() (all map[string]json.RawMessage, hosts []string) {
	body, _ := os.ReadFile(clientPath())
	if json.Unmarshal(body, &all) != nil || all == nil {
		all = map[string]json.RawMessage{}
	}
	_ = json.Unmarshal(all[clientHostsKey], &hosts)
	return all, hosts
}

// RecentHosts lists the hosts connected to from here, most recent first.
func RecentHosts() []string {
	_, hosts := readClient()
	return hosts
}

func RememberHost(host string) error {
	return editHosts(func(hosts []string) []string { return append([]string{host}, without(hosts, host)...) })
}

func ForgetHost(host string) error {
	return editHosts(func(hosts []string) []string { return without(hosts, host) })
}

func without(hosts []string, host string) []string {
	return slices.DeleteFunc(hosts, func(known string) bool { return known == host })
}

func editHosts(edit func([]string) []string) error {
	path := clientPath()
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	return atomicfile.WithLock(path+".lock", clientFileMode, func() error {
		all, hosts := readClient()
		all[clientHostsKey], _ = json.Marshal(edit(hosts))
		body, err := json.MarshalIndent(all, "", "  ")
		if err != nil {
			return err
		}
		return atomicfile.Replace(path, append(body, '\n'), clientFileMode)
	})
}
