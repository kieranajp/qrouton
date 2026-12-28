//go:build !linux

package service

import "context"

const Supported = false

func Query(context.Context) (State, error) { return State{}, ErrNoManager }

func Enable(context.Context, string) error { return ErrUnsupported }

func Disable(context.Context) error { return ErrUnsupported }

func Start(context.Context) error { return ErrUnsupported }

func Restart(context.Context) error { return ErrUnsupported }

func Stop(context.Context) error { return ErrUnsupported }

func QueueStop(context.Context) error { return ErrUnsupported }

func ClearFailure(context.Context) {}

func Environment(context.Context) ([]string, error) { return nil, ErrNoManager }

func Settle(context.Context, func(State) bool) (State, error) { return State{}, nil }
