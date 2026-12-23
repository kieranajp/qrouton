package desktop

import (
	"context"
	"errors"
	"log"
	"strings"
	"sync"
	"unicode/utf8"

	"github.com/kieranajp/qrouton/internal/api"
	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
)

// answerer makes the core's calls on this machine. Each runs on its own
// goroutine, so a slow tool never holds back the event stream.
type answerer struct {
	ctx     context.Context
	local   core.Client
	answers qroutonv1.CapabilityServiceClient
	// alert tells the user what the daemon has to say.
	alert func(text string)

	mu sync.Mutex
	// shown is the seq of the newest session-shown call retitled, so two
	// calls racing each other cannot leave the older title up.
	shown uint64
}

// advertised is every capability local can answer, for Hello.
func advertised(local core.Client) []string {
	var names []string
	for _, capability := range core.Capabilities {
		if local.Supports(capability) {
			names = append(names, string(capability))
		}
	}
	return names
}

func (a *answerer) handle(seq uint64, req *qroutonv1.CapabilityRequest) {
	switch call := req.GetCall().(type) {
	case *qroutonv1.CapabilityRequest_Raise:
		go a.local.Raise()
	case *qroutonv1.CapabilityRequest_Notice:
		if a.alert != nil {
			go a.alert(call.Notice.GetText())
		}
	case *qroutonv1.CapabilityRequest_SessionShown:
		go a.retitle(seq, string(call.SessionShown.GetRoot()))
	case *qroutonv1.CapabilityRequest_Chime:
		go a.local.Chime(string(call.Chime.GetSessionRoot()))
	default:
		go a.answer(req)
	}
}

// restart follows the stream to another daemon, whose sequence starts afresh.
func (a *answerer) restart() {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.shown = 0
}

func (a *answerer) retitle(seq uint64, root string) {
	a.mu.Lock()
	defer a.mu.Unlock()
	if seq < a.shown {
		return
	}
	a.shown = seq
	a.local.SessionShown(root)
}

func (a *answerer) answer(req *qroutonv1.CapabilityRequest) {
	reply := &qroutonv1.CapabilityServiceAnswerRequest{Id: req.GetId()}
	var err error
	switch call := req.GetCall().(type) {
	case *qroutonv1.CapabilityRequest_Focused:
		reply.Focused = a.local.Focused()
	case *qroutonv1.CapabilityRequest_Reveal:
		err = a.local.Reveal(string(call.Reveal.GetPath()))
	case *qroutonv1.CapabilityRequest_OpenText:
		err = a.local.OpenText(string(call.OpenText.GetPath()))
	case *qroutonv1.CapabilityRequest_CopyImage:
		err = a.local.CopyImage(string(call.CopyImage.GetPath()))
	case *qroutonv1.CapabilityRequest_CopyFile:
		err = a.local.CopyFile(string(call.CopyFile.GetPath()))
	default:
		err = core.ErrUnavailable
	}
	if err != nil {
		text := strings.ToValidUTF8(err.Error(), string(utf8.RuneError))
		reply.Error, reply.Unavailable = &text, errors.Is(err, core.ErrUnavailable)
	}
	// NO_CALL is a call the core stopped waiting for, and a closing stack ends a late one.
	if _, err := a.answers.Answer(a.ctx, reply); err != nil && a.ctx.Err() == nil && !errors.Is(api.FromStatus(err), api.ErrNoCall) {
		log.Printf(answerLogFormat, err)
	}
}
