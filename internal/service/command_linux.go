package service

import (
	"bytes"
	"context"
	"fmt"
	"os/exec"
	"strings"
)

// command runs systemctl against the user manager and answers its output. The
// caller's ctx is its only time limit.
func command(ctx context.Context, args ...string) (string, error) {
	var out, said bytes.Buffer
	cmd := exec.CommandContext(ctx, systemctl(), append([]string{userFlag}, args...)...)
	cmd.Stdout, cmd.Stderr = &out, &said
	cmd.WaitDelay = settleInterval
	err := cmd.Run()
	if err != nil && ctx.Err() != nil {
		return "", ctx.Err()
	}
	if text := strings.TrimSpace(said.String()); err != nil && text != "" {
		return "", fmt.Errorf("%w: %s", err, text)
	}
	return out.String(), err
}

func quickly(ctx context.Context, args ...string) (string, error) {
	ctx, cancel := context.WithTimeout(ctx, commandTimeout)
	defer cancel()
	return command(ctx, args...)
}
