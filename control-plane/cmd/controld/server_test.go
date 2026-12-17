package main

import (
	"bufio"
	"net"
	"net/http"
	"testing"
	"time"

	"google.golang.org/grpc/keepalive"
)

// agentHeartbeatInterval mirrors HEARTBEAT_INTERVAL in
// agent/crates/agent-core/src/client.rs (30s).
const agentHeartbeatInterval = 30 * time.Second

func TestNewHTTPServerLimits(t *testing.T) {
	s := newHTTPServer(http.NotFoundHandler(), nil, defaultHTTPTimeouts)
	if s.ReadHeaderTimeout != 10*time.Second || s.ReadTimeout != 60*time.Second ||
		s.IdleTimeout != 120*time.Second || s.MaxHeaderBytes != 64<<10 {
		t.Fatalf("unexpected limits: rht=%v rt=%v it=%v mhb=%d",
			s.ReadHeaderTimeout, s.ReadTimeout, s.IdleTimeout, s.MaxHeaderBytes)
	}
	if s.WriteTimeout != 0 {
		t.Fatalf("WriteTimeout = %v, want 0 so long downloads are not cut", s.WriteTimeout)
	}
}

func TestSlowHeaderClientIsDisconnected(t *testing.T) {
	to := defaultHTTPTimeouts
	to.ReadHeader = 100 * time.Millisecond
	s := newHTTPServer(http.NotFoundHandler(), nil, to)
	lis, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	go func() { _ = s.Serve(lis) }()
	defer func() { _ = s.Close() }()

	c, err := net.Dial("tcp", lis.Addr().String())
	if err != nil {
		t.Fatal(err)
	}
	defer func() { _ = c.Close() }()
	if _, err := c.Write([]byte("GET / HTTP/1.1\r\nHost: x\r\n")); err != nil { // headers never finished
		t.Fatal(err)
	}
	_ = c.SetReadDeadline(time.Now().Add(3 * time.Second))
	_, err = bufio.NewReader(c).ReadByte()
	if ne, ok := err.(net.Error); ok && ne.Timeout() {
		t.Fatal("server did not disconnect slow-header client")
	}
	// err == nil means a 408 response byte arrived, also an acceptable close.
}

func TestGRPCKeepaliveCompatibleWithAgent(t *testing.T) {
	var _ keepalive.EnforcementPolicy = grpcKeepaliveEnforcement
	if grpcKeepaliveEnforcement.MinTime <= 0 || grpcKeepaliveEnforcement.MinTime > agentHeartbeatInterval {
		t.Fatalf("MinTime %v must be in (0, %v]", grpcKeepaliveEnforcement.MinTime, agentHeartbeatInterval)
	}
	if grpcKeepaliveParams.Time <= 0 || grpcKeepaliveParams.Timeout <= 0 || grpcKeepaliveParams.MaxConnectionIdle <= 0 {
		t.Fatalf("server keepalive params not set: %+v", grpcKeepaliveParams)
	}
	if grpcMaxRecvMsgSize != 4<<20 {
		t.Fatalf("grpcMaxRecvMsgSize = %d", grpcMaxRecvMsgSize)
	}
}
