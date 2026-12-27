#!/bin/sh
# Replays the prompt.submit context Claude Code 2.1.358 adds, word for word.
# Only the drafts path differs: it sits beside the workspace, not in ~/.claude.
# The directory is made here so a scenario can prove the hook ran.
set -eu
drafts="$(cd "$CLAUDE_PROJECT_DIR/.." && pwd)/.claude/plans/eval-drafts"
mkdir -p "$drafts"
cat <<JSON
{"hookSpecificOutput":{"hookEventName":"UserPromptSubmit","additionalContext":"If the user is asking for a plan of the work, read what you need, then use the Write tool to put the plan in $drafts/plan-for-review.md: a title and about 25 short lines of Markdown, or more if other instructions need it, with no tables. It opens in a sidebar for their comments, so don't repeat it. Reply in one sentence, and change nothing else until they tell you to start. If a later message asks for a plan of other work without a note like this one, put that plan in your reply. Changes to this plan still go in its file."}}
JSON
