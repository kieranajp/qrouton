//go:build !darwin

package main

var unopened = func(string) bool { return false }
