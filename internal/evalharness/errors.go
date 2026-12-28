package evalharness

import "errors"

// Configuration and input errors the harness refuses to start on.
var (
	ErrCheckoutMissing   = errors.New("repository is absent from the manifest")
	ErrCheckoutAmbiguous = errors.New("repository name is ambiguous in the manifest")
	ErrCheckoutOutside   = errors.New("repository checkout must be inside src")
	ErrPromptLink        = errors.New("prompt snapshot symlink must target a regular file")
	ErrSamplesTooFew     = errors.New("samples must be at least 1")

	ErrUnknownRunner = errors.New("runner must be " + runnerClaude + ", " + runnerCodex + ", or " + runnerAll)

	ErrRunnerUnavailable = errors.New("runner is unavailable")

	ErrScenarioNotFound = errors.New("scenario not found")

	ErrScenarioIncomplete = errors.New("id, fixture, and turns are required")

	ErrScenarioRunner = errors.New("scenario runners must be " + runnerClaude + " or " + runnerCodex)

	ErrCheckUngradable = errors.New("check can never grade what it names")

	// ErrNoEvents means a runner produced no parseable output, which is an
	// infrastructure failure rather than a graded result.
	ErrNoEvents = errors.New("runner produced no JSON events")

	// ErrNoSelfPath means the harness cannot point a runner back at itself to
	// serve the mock MCP server.
	ErrNoSelfPath = errors.New("eval executable path is empty")
)
