package hostos

import "errors"

// ErrSymlinkPrivilege means Windows refused a symlink to an unprivileged user.
var ErrSymlinkPrivilege = errors.New("Windows refused a symlink; turn on Developer Mode in Settings, then try again")
