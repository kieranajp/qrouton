package remote

import (
	"context"
	"encoding/json"
	"fmt"
	"net"
	"path/filepath"
	"strings"

	"github.com/kieranajp/qrouton/internal/workbench"
)

// AskpassEnvVar tells this program that ssh is asking it something, and where
// to send the question. Only ssh may carry it.
const AskpassEnvVar = "QROUTON_ASKPASS"

// Ask puts ssh's question to the user, and answers false when there is no answer.
type Ask func(ctx context.Context, question string) (answer string, ok bool)

// Listen passes one attempt's questions to ask until stop. Nothing here may
// log an answer.
func Listen(ctx context.Context, ask Ask) (address string, stop func(), err error) {
	socket, err := workbench.NewSocketPath()
	if err != nil {
		return "", nil, err
	}
	// Not .sock, which a launch would take for an old daemon's.
	address = strings.TrimSuffix(socket, filepath.Ext(socket)) + ".ask"
	listener, err := net.Listen("unix", address)
	if err != nil {
		return "", nil, err
	}
	ctx, end := context.WithCancel(ctx)
	done := make(chan struct{})
	go func() {
		defer close(done)
		for {
			conn, err := listener.Accept()
			if err != nil {
				return
			}
			put(ctx, conn, ask)
		}
	}()
	return address, func() {
		end()
		_ = listener.Close()
		<-done
	}, nil
}

func put(ctx context.Context, conn net.Conn, ask Ask) {
	defer conn.Close()
	ctx, withdraw := context.WithCancel(ctx)
	defer withdraw()
	defer context.AfterFunc(ctx, func() { _ = conn.Close() })()
	var question string
	if json.NewDecoder(conn).Decode(&question) != nil {
		return
	}
	go func() {
		// The helper says nothing more, so this returns when ssh gives up on it.
		_, _ = conn.Read(make([]byte, 1))
		withdraw()
	}()
	if answer, ok := ask(ctx, question); ok {
		_ = json.NewEncoder(conn).Encode(answer)
	}
}

// Askpass is this program run by ssh: it passes the question on, prints the
// answer for ssh to read, and gives the exit code.
func Askpass(address string, args []string) int {
	conn, err := net.Dial("unix", address)
	if err != nil {
		return 1
	}
	defer conn.Close()
	var answer string
	if json.NewEncoder(conn).Encode(strings.Join(args, " ")) != nil || json.NewDecoder(conn).Decode(&answer) != nil {
		return 1
	}
	fmt.Println(answer)
	return 0
}
