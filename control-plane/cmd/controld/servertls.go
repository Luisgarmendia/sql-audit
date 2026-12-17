package main

import (
	"crypto/tls"
	"crypto/x509"
	"fmt"
	"os"
	"path/filepath"
	"time"

	"google.golang.org/grpc/credentials"

	"github.com/sqlaudit/control-plane/internal/ca"
)

// serverCertCheckInterval is how often a running controld checks whether its
// gRPC server certificate needs renewal.
const serverCertCheckInterval = 24 * time.Hour

// serverCertsServed reports whether certFile and keyFile are the files that
// ca.ServerCerts maintains in dataDir, i.e. the ones renewal rewrites.
func serverCertsServed(dataDir, certFile, keyFile string) bool {
	return filepath.Clean(certFile) == filepath.Clean(filepath.Join(dataDir, "server.crt")) &&
		filepath.Clean(keyFile) == filepath.Clean(filepath.Join(dataDir, "server.key"))
}

// reloadingServerTLS builds the mTLS transport credentials like
// ingest.ServerTLS, but the server certificate comes from certs on every
// handshake, so a renewal takes effect without a restart.
func reloadingServerTLS(certs *ca.ServerCerts, caFile string) (credentials.TransportCredentials, error) {
	caPEM, err := os.ReadFile(caFile)
	if err != nil {
		return nil, fmt.Errorf("read client CA: %w", err)
	}
	pool := x509.NewCertPool()
	if !pool.AppendCertsFromPEM(caPEM) {
		return nil, fmt.Errorf("client CA %s contains no PEM certificate", caFile)
	}
	return credentials.NewTLS(&tls.Config{
		GetCertificate: certs.GetCertificate,
		ClientCAs:      pool,
		ClientAuth:     tls.RequireAndVerifyClientCert,
		MinVersion:     tls.VersionTLS13,
	}), nil
}
