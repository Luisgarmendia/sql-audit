package api

import (
	"crypto/tls"
	"fmt"
)

// LoadHTTPTLSConfig loads the HTTPS certificate/key pair for the HTTP API.
// TLS 1.2 is the minimum version; Go negotiates TLS 1.3 when the client
// supports it.
func LoadHTTPTLSConfig(certFile, keyFile string) (*tls.Config, error) {
	cert, err := tls.LoadX509KeyPair(certFile, keyFile)
	if err != nil {
		return nil, fmt.Errorf("load http tls certificate/key: %w", err)
	}
	return &tls.Config{
		MinVersion:   tls.VersionTLS12,
		Certificates: []tls.Certificate{cert},
	}, nil
}
