// Package link keeps one ssh sign-in to a host for every window and command
// that uses it. A link process owns ssh, and whoever holds the link shares it.
package link

// Format numbers the messages. It is part of the sockets' names, so builds
// that would not understand each other never share a link.
const Format = 1

type Kind string

const (
	KindState     Kind = "state"
	KindOutput    Kind = "output"
	KindQuestion  Kind = "question"
	KindWithdrawn Kind = "withdrawn"
)

type State string

const (
	Connecting State = "connecting"
	Up         State = "up"
	Retrying   State = "retrying"
	Stopped    State = "stopped"
)

// Reason is empty for a failure that is none of these, whose text says more.
type Reason string

const (
	Lost        Reason = "lost"
	Unreachable Reason = "unreachable"
	Refused     Reason = "refused"
	HostKey     Reason = "host_key"
	NoDaemon    Reason = "no_daemon"
	NotFound    Reason = "not_found"
	Version     Reason = "version"
)

// final reports a failure that trying again would only repeat.
func (r Reason) final() bool { return r == Refused || r == HostKey || r == Version }

// Event is one line from the link to a holder.
type Event struct {
	Format int  `json:"format"`
	Kind   Kind `json:"kind"`

	State State `json:"state,omitempty"`
	// Tried marks the end of the attempt that this holder asked for.
	Tried bool `json:"tried,omitempty"`
	// Socket is where gRPC clients attach. It never changes.
	Socket string `json:"socket,omitempty"`
	// Build is the host's, where it is known.
	Build  string `json:"build,omitempty"`
	Reason Reason `json:"reason,omitempty"`
	// Text is all that ssh said of a failure, or qrouton's words if Own is set.
	Text string `json:"text,omitempty"`
	Own  bool   `json:"own,omitempty"`

	// Output is what ssh printed, byte for byte, and base64 in JSON.
	Output []byte `json:"output,omitempty"`

	// ID names a question, both when it is asked and when it is withdrawn.
	ID       uint64 `json:"id,omitempty"`
	Question string `json:"question,omitempty"`
}

type Verb string

const (
	Try    Verb = "try"
	Answer Verb = "answer"
	Cancel Verb = "cancel"
)

// Request is one line from a holder to the link. An answer's text is a secret.
type Request struct {
	Verb Verb `json:"verb"`
	// Ask lets the attempt put ssh's questions to this holder.
	Ask  bool   `json:"ask,omitempty"`
	ID   uint64 `json:"id,omitempty"`
	Text string `json:"text,omitempty"`
}
