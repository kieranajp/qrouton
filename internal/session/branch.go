package session

import (
	"context"
	"strings"
	"unicode/utf8"
)

const (
	branchNameLimit      = 200
	branchForbiddenChars = " ~^:?*[\\"
	branchLockSuffix     = ".lock"
	branchReflogOpen     = "@{"
	branchAt             = "@"
	branchDoubleSlash    = "//"
)

// ValidBranchName applies git's check-ref-format rules to a branch name, plus a
// byte limit.
func ValidBranchName(name string) bool {
	if name == "" || len(name) > branchNameLimit || !utf8.ValidString(name) || name == branchAt {
		return false
	}
	if strings.HasPrefix(name, "-") || strings.HasPrefix(name, branchSeparator) || strings.HasSuffix(name, branchSeparator) || strings.HasSuffix(name, ".") {
		return false
	}
	if strings.Contains(name, rangeSeparator) || strings.Contains(name, branchReflogOpen) || strings.Contains(name, branchDoubleSlash) {
		return false
	}
	if strings.ContainsFunc(name, func(r rune) bool { return r < 0x20 || r == 0x7f || strings.ContainsRune(branchForbiddenChars, r) }) {
		return false
	}
	for _, part := range strings.Split(name, branchSeparator) {
		if strings.HasPrefix(part, ".") || strings.HasSuffix(part, branchLockSuffix) {
			return false
		}
	}
	return true
}

// branchTaken reports whether the mirror holds the branch locally or as a
// remote head. The mirror must already be fetched.
func branchTaken(ctx context.Context, mirror, branch string) bool {
	return mirrorHasBranch(ctx, mirror, branch) ||
		gitOK(ctx, dirFlag, mirror, showRefCmd, verifyFlag, quietLongFlag, remoteBranchRef+branch)
}
