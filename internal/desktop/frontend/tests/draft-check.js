import { DRAFT_FIELDS, REPO_ROLES } from "../src/lib/bridge/generated.js";

export const NO_EDITING_REPO = "At least one editing repo is needed.";

/** The daemon's repository rule, for fixtures that answer Check. */
export const checkRepos = (draft) =>
  draft?.repos?.some(({ role }) => role === REPO_ROLES.EDITING)
    ? []
    : [{ field: DRAFT_FIELDS.REPOS, message: NO_EDITING_REPO }];
