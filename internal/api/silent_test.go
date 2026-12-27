package api

import (
	"net"
	"path/filepath"
	"sync"
	"testing"
	"time"

	"google.golang.org/grpc/keepalive"
)

// quietProxy passes connections on to path until the returned function stops
// every byte, with nothing closed at either end.
func quietProxy(t *testing.T, path string) (proxy string, hush func()) {
	t.Helper()
	proxy = filepath.Join(privateDir(t), "proxy.grpc")
	listener, err := net.Listen("unix", proxy)
	if err != nil {
		t.Fatal(err)
	}
	var passing sync.RWMutex
	copyOn := func(to, from net.Conn) {
		buf := make([]byte, 32<<10)
		for {
			n, err := from.Read(buf)
			passing.RLock()
			_, _ = to.Write(buf[:n])
			passing.RUnlock()
			if err != nil {
				_ = to.Close()
				return
			}
		}
	}
	go func() {
		for {
			client, err := listener.Accept()
			if err != nil {
				return
			}
			server, err := net.Dial("unix", path)
			if err != nil {
				_ = client.Close()
				return
			}
			go copyOn(server, client)
			go copyOn(client, server)
		}
	}()
	t.Cleanup(func() { _ = listener.Close() })
	return proxy, func() {
		passing.Lock()
		t.Cleanup(passing.Unlock)
	}
}

// Catches a frozen window, or one behind a dead link, keeping its terminals
// until TCP gives up, and an idle window dropped along with it.
func TestASilentClientLetsGo(t *testing.T) {
	was, grace := silence, clientGrace
	silence, clientGrace = keepalive.ServerParameters{Time: time.Second, Timeout: time.Second}, 500*time.Millisecond
	t.Cleanup(func() { silence, clientGrace = was, grace })

	hub, path, _, tab := serveFlood(t, "exec cat")
	proxy, hush := quietProxy(t, path)
	silent, idle := openViewer(t, proxy, true, 0), openViewer(t, path, true, 0)
	silent.drive(tab)
	idle.watch(tab)
	stream, began := hub.streamFor(idle.id), time.Now()
	hush()
	for hub.streamFor(silent.id) != nil {
		if time.Since(began) > 10*time.Second {
			t.Fatal("the silent client kept its stream")
		}
		time.Sleep(10 * time.Millisecond)
	}
	for {
		hub.mu.Lock()
		owner := hub.controls[tab].owner
		hub.mu.Unlock()
		if owner == "" {
			break
		}
		if time.Since(began) > 15*time.Second {
			t.Fatal("the silent client kept its terminal")
		}
		time.Sleep(10 * time.Millisecond)
	}
	time.Sleep(time.Until(began.Add(5 * time.Second)))
	if stream == nil || hub.streamFor(idle.id) != stream {
		t.Fatal("a client that was only idle lost its stream")
	}
	idle.drive(tab)
}
