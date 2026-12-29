package hosts

import "errors"

const (
	commandName  = "hosts"
	commandUsage = "list the machines connected to from here"

	forgetFlag  = "forget"
	forgetUsage = "take this host off the list first"
)

var errArguments = errors.New("this takes no arguments")
