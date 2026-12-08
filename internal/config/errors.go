package config

import "errors"

var (
	ErrThoughtsRoot      = errors.New(`each extra thoughts root needs its own id (not "default") and at least one org`)
	ErrThoughtsOrg       = errors.New("an org maps to two thoughts roots")
	ErrStickerColour     = errors.New("not a sticker colour")
	ErrStickerSymbol     = errors.New("not a sticker symbol")
	ErrThoughtsHoldsRoot = errors.New("a thoughts folder must not be or contain the sessions root")
	ErrProfileID         = errors.New("each runner profile needs an id and a label")
	ErrProfileDuplicate  = errors.New("a runner has two profiles with one id")
	ErrProfileDir        = errors.New("a runner profile's folder must be an absolute, clean path")

	ErrBrowserTokenMode    = errors.New("the browser token file must be a regular file only its owner can read; fix its mode or delete it")
	ErrBrowserTokenInvalid = errors.New("the browser token file must hold 64 lowercase hex characters; delete it for a new one")
)
