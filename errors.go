package main

import "errors"

var (
	errDesktop           = errors.New("unknown desktop, use --desktop wails or --desktop gpui")
	errGPUIAttachOnly    = errors.New("--attach requires --desktop gpui")
	errGPUIUnsupported   = errors.New("use qrouton --desktop wails for setup, tickets and session creation")
	errGPUIResolve       = errors.New("workbench endpoint lookup accepts no other options")
	errGPUIAttachOptions = errors.New("GPUI attach does not accept tickets, session arguments or launcher overrides, use --desktop wails")
	errGPUIAbsent        = errors.New("no workbench is running, open a session with qrouton --desktop wails first")
	errGPUILegacy        = errors.New("this workbench has no published gRPC endpoint, use qrouton --desktop wails")
	errGPUIBinary        = errors.New("expected a trusted executable qrouton-gpui beside qrouton, run make gpui-build or use --desktop wails")
	errGPUIHandshake     = errors.New("cannot attach to this daemon, check compatibility or use --desktop wails")
)
