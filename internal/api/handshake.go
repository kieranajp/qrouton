package api

import (
	"cmp"
	"context"
	"crypto/sha256"
	"encoding/hex"
	"io"
	"os"
	"runtime/debug"
	"slices"
	"sync"
	"time"

	qroutonv1 "github.com/kieranajp/qrouton/internal/api/gen/qrouton/v1"
	"github.com/kieranajp/qrouton/internal/core"
	"github.com/kieranajp/qrouton/internal/randomid"
	"google.golang.org/grpc"
	"google.golang.org/grpc/codes"
	"google.golang.org/grpc/metadata"
	"google.golang.org/grpc/status"
)

// ProtocolVersion is the one number both ends must agree on.
const ProtocolVersion uint32 = 2

// ClientHeader carries the id Hello issued on every later call.
const ClientHeader = "x-qrouton-client"

// BuildTrailer carries the daemon's build when Hello refuses a protocol, since
// there is then no response to hold it.
const BuildTrailer = "x-qrouton-build"

// SeqHeader names the last seq a new event stream will not carry.
const SeqHeader = "x-qrouton-seq"

// Build names this binary: the packaged version, or the VCS revision of a dev
// build. A dirty tree builds many binaries at one revision, so those also carry
// a digest of the binary itself.
func Build(version string) string {
	if version != "" {
		return version
	}
	return devBuild()
}

// Revision is the commit this binary was built from, and empty when the build
// recorded none. A tree not known to be clean counts as modified.
func Revision() (revision string, modified bool) {
	modified = true
	if info, ok := debug.ReadBuildInfo(); ok {
		for _, setting := range info.Settings {
			switch setting.Key {
			case "vcs.revision":
				revision = setting.Value
			case "vcs.modified":
				modified = setting.Value != "false"
			}
		}
	}
	return revision, modified
}

var devBuild = sync.OnceValue(func() string {
	revision, modified := Revision()
	if revision != "" && !modified {
		return revision
	}
	return cmp.Or(revision, "dev") + "-" + ownDigest()
})

func ownDigest() string {
	path := "/proc/self/exe"
	if _, err := os.Stat(path); err != nil {
		if path, err = os.Executable(); err != nil {
			return ""
		}
	}
	file, err := os.Open(path)
	if err != nil {
		return ""
	}
	defer file.Close()
	digest := sha256.New()
	if _, err := io.Copy(digest, file); err != nil {
		return ""
	}
	return hex.EncodeToString(digest.Sum(nil))[:12]
}

// clientGrace is how long a client without a stream keeps its terminals.
var clientGrace = 30 * time.Second

type client struct {
	viewState
	view bool
	// wantsHost marks a view that would follow the host if nobody else did.
	wantsHost    bool
	scale        int
	expiry       *time.Timer
	name         string
	build        string
	capabilities []string
	// hello orders clients by when they said Hello.
	hello uint64
}

type clients struct {
	expiredLocked func(id string)
	mu            sync.Mutex
	byID          map[string]*client
	instance      string
	hello         uint64
	// closed is why there are no more clients, once byID is nil.
	closed error
}

func (c *clients) add(next client) string {
	id := randomid.Hex(16)
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.byID == nil {
		return ""
	}
	c.hello++
	next.hello = c.hello
	c.byID[id] = &next
	c.expireLocked(id)
	return id
}

// Stop may race a callback that already started before the client reconnected.
func (c *clients) expireLocked(id string) {
	known := c.byID[id]
	var timer *time.Timer
	timer = time.AfterFunc(clientGrace, func() {
		c.mu.Lock()
		defer c.mu.Unlock()
		if known.expiry == timer {
			delete(c.byID, id)
			if c.expiredLocked != nil {
				c.expiredLocked(id)
			}
		}
	})
	known.expiry = timer
}

// advertising names every client that advertised capability, newest first.
func (c *clients) advertising(capability core.Capability) []string {
	type ranked struct {
		id    string
		hello uint64
	}
	c.mu.Lock()
	var found []ranked
	for id, known := range c.byID {
		if slices.Contains(known.capabilities, string(capability)) {
			found = append(found, ranked{id: id, hello: known.hello})
		}
	}
	c.mu.Unlock()
	slices.SortFunc(found, func(a, b ranked) int { return cmp.Compare(b.hello, a.hello) })
	ids := make([]string, len(found))
	for i, known := range found {
		ids[i] = known.id
	}
	return ids
}

func clientID(ctx context.Context) string {
	ids := metadata.ValueFromIncomingContext(ctx, ClientHeader)
	if len(ids) != 1 {
		return ""
	}
	return ids[0]
}

// unknown is what a call without a current id is told, and nil for one with it.
// A window that calls as the user stops the daemon hears that instead.
func (c *clients) unknown(ctx context.Context) error {
	c.mu.Lock()
	defer c.mu.Unlock()
	if _, ok := c.byID[clientID(ctx)]; ok {
		return nil
	}
	if c.closed == ErrWorkbenchStopped {
		return ToStatus(c.closed)
	}
	return status.Error(codes.Unauthenticated, ErrNoClient.Error())
}

func (c *clients) closing() error {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.closed
}

type workbenchService struct {
	hub *Hub
	qroutonv1.UnimplementedWorkbenchServiceServer
	build   string
	clients *clients
	core    *core.Core
}

// Hello accepts a different build, which the client reports, but not a different protocol.
func (w *workbenchService) Hello(ctx context.Context, req *qroutonv1.HelloRequest) (*qroutonv1.HelloResponse, error) {
	if req.GetProtocol() != ProtocolVersion {
		_ = grpc.SetTrailer(ctx, metadata.Pairs(BuildTrailer, w.build))
		return nil, status.Error(codes.FailedPrecondition, protocolMismatch(req.GetProtocol(), ProtocolVersion).Error())
	}
	var windows uint32
	if w.hub != nil {
		windows = w.hub.windows()
	}
	id := w.clients.add(client{name: req.GetClientName(), build: req.GetBuild(), capabilities: slices.Clone(req.GetCapabilities())})
	if id == "" {
		return nil, w.clients.closing()
	}
	return &qroutonv1.HelloResponse{WindowCount: windows, ClientId: id, Protocol: ProtocolVersion, Build: w.build,
		InstanceId: w.clients.instance, GraceSeconds: uint32(clientGrace / time.Second)}, nil
}

func (h *Hub) windows() (count uint32) {
	h.mu.Lock()
	defer h.mu.Unlock()
	for _, sub := range h.subs {
		if slices.Contains(sub.capabilities, string(core.CapabilityWindow)) {
			count++
		}
	}
	return count
}

func (c *clients) unary(ctx context.Context, req any, info *grpc.UnaryServerInfo, handler grpc.UnaryHandler) (any, error) {
	if info.FullMethod != qroutonv1.WorkbenchService_Hello_FullMethodName {
		if err := c.unknown(ctx); err != nil {
			return nil, err
		}
	}
	resp, err := handler(ctx, req)
	return resp, ToStatus(err)
}

func (c *clients) stream(srv any, ss grpc.ServerStream, _ *grpc.StreamServerInfo, handler grpc.StreamHandler) error {
	if err := c.unknown(ss.Context()); err != nil {
		return err
	}
	return ToStatus(handler(srv, ss))
}

// Identified sends the client id Hello issued with every call made through conn.
func Identified(conn grpc.ClientConnInterface, id string) grpc.ClientConnInterface {
	return IdentifiedBy(conn, func() string { return id })
}

// IdentifiedBy reads the current client id when each call starts.
func IdentifiedBy(conn grpc.ClientConnInterface, id func() string) grpc.ClientConnInterface {
	return identified{conn: conn, id: id}
}

type identified struct {
	conn grpc.ClientConnInterface
	id   func() string
}

func (i identified) Invoke(ctx context.Context, method string, args, reply any, opts ...grpc.CallOption) error {
	return i.conn.Invoke(metadata.AppendToOutgoingContext(ctx, ClientHeader, i.id()), method, args, reply, opts...)
}

func (i identified) NewStream(ctx context.Context, desc *grpc.StreamDesc, method string, opts ...grpc.CallOption) (grpc.ClientStream, error) {
	return i.conn.NewStream(metadata.AppendToOutgoingContext(ctx, ClientHeader, i.id()), desc, method, opts...)
}

func (w *workbenchService) Offer(ctx context.Context, req *qroutonv1.WorkbenchServiceOfferRequest) (*qroutonv1.WorkbenchServiceOfferResponse, error) {
	outcome, err := w.core.Assembly.OfferFor(req.GetUrl(), req.GetPrompt(), w.hub.present(ctx))
	if err != nil {
		return nil, err
	}
	return &qroutonv1.WorkbenchServiceOfferResponse{Outcome: outcome}, nil
}

func (w *workbenchService) CurrentSession(ctx context.Context, _ *qroutonv1.WorkbenchServiceCurrentSessionRequest) (*qroutonv1.WorkbenchServiceCurrentSessionResponse, error) {
	resp := &qroutonv1.WorkbenchServiceCurrentSessionResponse{}
	shown := w.core.Sessions.Current()
	if slug, view := w.hub.target(ctx); view {
		shown = w.core.Sessions.BySlug(slug)
	}
	if shown != nil {
		resp.Root = []byte(shown.Root())
	}
	return resp, nil
}

func (w *workbenchService) OpenSession(ctx context.Context, req *qroutonv1.WorkbenchServiceOpenSessionRequest) (*qroutonv1.WorkbenchServiceOpenSessionResponse, error) {
	if err := w.core.OpenSessionFor(string(req.GetRoot()), req.GetResume(), w.hub.present(ctx)); err != nil {
		return nil, err
	}
	return &qroutonv1.WorkbenchServiceOpenSessionResponse{}, nil
}

func (w *workbenchService) CheckPlacement(context.Context, *qroutonv1.WorkbenchServiceCheckPlacementRequest) (*qroutonv1.WorkbenchServiceCheckPlacementResponse, error) {
	w.core.Placement.CheckInBackground()
	return &qroutonv1.WorkbenchServiceCheckPlacementResponse{}, nil
}
