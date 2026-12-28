package shellenv

import (
	"bytes"
	"io"
	"net"
	"os"
	"path/filepath"
	"strings"

	"github.com/kieranajp/qrouton/internal/workbench"
)

// Send gives this process's environment to the daemon listening at socket.
func Send(socket string) error {
	dir, err := workbench.SocketDirectory()
	if err != nil {
		return err
	}
	info, err := os.Lstat(socket)
	if err != nil {
		return err
	}
	if filepath.Dir(socket) != dir || info.Mode()&os.ModeSocket == 0 {
		return ErrNotOurs
	}
	conn, err := net.Dial("unix", socket)
	if err != nil {
		return err
	}
	defer conn.Close()
	return send(conn, os.Environ())
}

// send ends each entry with a zero byte, which none can hold, and the whole with
// one more, so that a sender cut short is noticed.
func send(to io.Writer, env []string) error {
	var answer bytes.Buffer
	for _, entry := range env {
		if entry != "" {
			answer.WriteString(entry)
			answer.WriteByte(0)
		}
	}
	answer.WriteByte(0)
	_, err := answer.WriteTo(to)
	return err
}

func receive(from io.Reader) ([]string, error) {
	body, err := io.ReadAll(io.LimitReader(from, answerLimit))
	if err != nil {
		return nil, err
	}
	entries, whole := strings.CutSuffix(string(body), "\x00\x00")
	if !whole {
		return nil, ErrIncomplete
	}
	return strings.Split(entries, "\x00"), nil
}
