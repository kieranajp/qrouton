package main

import "errors"

var (
	errDesktop         = errors.New("unknown desktop, use --desktop wails or --desktop gpui")
	errGPUIUnsupported = errors.New("unexpected arguments for the GPUI desktop")
	errGPUIResolve     = errors.New("workbench endpoint lookup accepts no other options")
	errGPUIAbsent      = errors.New("no workbench is running, start qrouton --desktop gpui first")
	errGPUILegacy      = errors.New("this workbench has no published gRPC endpoint, use qrouton --desktop wails")
	errGPUIBinary      = errors.New("expected a trusted executable qrouton-gpui beside qrouton, run make gpui-build or use --desktop wails")
)

type storageError struct {
	message string
	cause   error
}

func (e *storageError) Error() string { return e.message }
func (e *storageError) Unwrap() error { return e.cause }
