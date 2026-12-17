package main

import (
	"crypto/tls"
	"net/http"
	"time"

	"google.golang.org/grpc"
	"google.golang.org/grpc/keepalive"
)

// httpTimeouts groups the per-connection limits of the HTTP server.
type httpTimeouts struct {
	ReadHeader time.Duration
	Read       time.Duration
	Idle       time.Duration
}

var defaultHTTPTimeouts = httpTimeouts{
	ReadHeader: 10 * time.Second,
	Read:       60 * time.Second,
	Idle:       120 * time.Second,
}

// maxHeaderBytes caps request headers (64 KiB).
const maxHeaderBytes = 64 << 10

// newHTTPServer builds the control-plane HTTP server with slowloris limits.
//
// WriteTimeout is deliberately 0: http.Server applies it to the whole response,
// and the backup ZIP, agent setup.exe/.run and CSV export downloads can be
// large and be fetched over slow links, so any fixed value would truncate
// legitimate transfers. Request bodies are small (MaxBytesReader in the
// handlers), so ReadTimeout covers them; idle connections are reaped by
// IdleTimeout.
func newHTTPServer(h http.Handler, tlsCfg *tls.Config, to httpTimeouts) *http.Server {
	return &http.Server{
		Handler:           h,
		TLSConfig:         tlsCfg,
		ReadHeaderTimeout: to.ReadHeader,
		ReadTimeout:       to.Read,
		IdleTimeout:       to.Idle,
		MaxHeaderBytes:    maxHeaderBytes,
	}
}

// Shutdown bound for both servers before falling back to a hard stop.
const shutdownTimeout = 15 * time.Second

// The agent (agent/crates/agent-core/src/client.rs, HEARTBEAT_INTERVAL = 30s)
// sends application-level heartbeats on the stream and configures no HTTP/2
// keepalive pings, so MinTime only needs to stay at or below that interval to
// never GOAWAY a healthy agent that later enables pings.
var (
	grpcKeepaliveParams = keepalive.ServerParameters{
		MaxConnectionIdle: 15 * time.Minute,
		Time:              2 * time.Minute,
		Timeout:           20 * time.Second,
	}
	grpcKeepaliveEnforcement = keepalive.EnforcementPolicy{
		MinTime:             20 * time.Second,
		PermitWithoutStream: true,
	}
)

// grpcMaxRecvMsgSize equals grpc-go's default (4 MiB), made explicit.
const grpcMaxRecvMsgSize = 4 << 20

func grpcServerOptions() []grpc.ServerOption {
	return []grpc.ServerOption{
		grpc.KeepaliveParams(grpcKeepaliveParams),
		grpc.KeepaliveEnforcementPolicy(grpcKeepaliveEnforcement),
		grpc.MaxRecvMsgSize(grpcMaxRecvMsgSize),
	}
}
