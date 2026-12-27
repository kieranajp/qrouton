// Package remote reaches a daemon on another machine through ssh. One end runs
// ssh and the other is the relay ssh starts there.
package remote

import (
	"fmt"
	"io"
	"net"
	"os"

	"github.com/kieranajp/qrouton/internal/workbench"
	"github.com/urfave/cli/v2"
)

// Relay joins this process's stdin and stdout to the running daemon until
// either side ends. It never starts one.
func Relay() error {
	daemon, err := net.Dial("unix", workbench.Discover().GRPC)
	if err != nil {
		return cli.Exit("", exitNoDaemon)
	}
	defer daemon.Close()
	// The first newline ends whatever a login shell left on the line.
	if _, err := fmt.Fprintf(os.Stdout, "\n%s\n", relayMark); err != nil {
		return err
	}
	ended := make(chan error, 2)
	go func() { _, err := io.Copy(daemon, os.Stdin); ended <- err }()
	go func() { _, err := io.Copy(os.Stdout, daemon); ended <- err }()
	return <-ended
}
