package svc

import (
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/pem"
	"errors"
	"fmt"
	"io/fs"
	"math/big"
	"net"
	"os"
	"strings"
	"time"

	"github.com/sqlaudit/control-plane/internal/config"
)

const (
	selfSignedCertName     = "http-tls.crt"
	selfSignedKeyName      = "http-tls.key"
	selfSignedValidity     = 365 * 24 * time.Hour
	selfSignedBackdate     = time.Hour
	selfSignedCertFileMode = 0o644
	selfSignedKeyFileMode  = 0o600
)

// SelfSignedPlan describes the self-signed HTTPS certificate install-service
// generates for the HTTP API: where it goes, who owns it and what it names.
// It is for testing and internal use; clients must trust it explicitly.
type SelfSignedPlan struct {
	CertPath, KeyPath string
	CertMode, KeyMode fs.FileMode
	Owner, Group      string
	DNSNames          []string
	IPs               []net.IP
}

// PlanSelfSigned builds the plan. Subject names are the machine hostname,
// localhost, the loopback IPs, the specific bind host of httpAddr (a wildcard
// bind adds nothing) and every --http-hosts entry.
func PlanSelfSigned(dataDir, hostname, httpAddr, httpHosts string) SelfSignedPlan {
	p := SelfSignedPlan{
		CertPath: joinUnix(dataDir, selfSignedCertName),
		KeyPath:  joinUnix(dataDir, selfSignedKeyName),
		CertMode: selfSignedCertFileMode,
		KeyMode:  selfSignedKeyFileMode,
		Owner:    ServiceUser,
		Group:    ServiceGroup,
	}
	seen := map[string]bool{}
	add := func(name string) {
		name = strings.TrimSpace(name)
		if name == "" || seen[strings.ToLower(name)] {
			return
		}
		seen[strings.ToLower(name)] = true
		if ip := net.ParseIP(name); ip != nil {
			if !ip.IsUnspecified() {
				p.IPs = append(p.IPs, ip)
			}
			return
		}
		p.DNSNames = append(p.DNSNames, name)
	}
	add(hostname)
	add("localhost")
	add("127.0.0.1")
	add("::1")
	if h, _, err := net.SplitHostPort(httpAddr); err == nil {
		add(h)
	}
	hosts, _ := config.ParseHTTPHosts(httpHosts)
	for _, h := range hosts {
		add(h)
	}
	return p
}

// WriteSelfSigned generates an ECDSA P-256 certificate and writes the pair
// with the modes in plan. An existing pair is kept so re-running
// install-service does not invalidate the certificate clients already trust.
// Ownership is applied by the caller.
func WriteSelfSigned(plan SelfSignedPlan, now time.Time) error {
	if fileExists(plan.CertPath) && fileExists(plan.KeyPath) {
		return nil
	}
	key, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		return fmt.Errorf("generate http tls key: %w", err)
	}
	serial, err := rand.Int(rand.Reader, new(big.Int).Lsh(big.NewInt(1), 127))
	if err != nil {
		return fmt.Errorf("generate certificate serial: %w", err)
	}
	cn := "sql-audit-platform"
	if len(plan.DNSNames) > 0 {
		cn = plan.DNSNames[0]
	}
	tmpl := &x509.Certificate{
		SerialNumber:          serial,
		Subject:               pkix.Name{CommonName: cn, Organization: []string{"SQL Audit Platform (self-signed)"}},
		NotBefore:             now.Add(-selfSignedBackdate),
		NotAfter:              now.Add(selfSignedValidity),
		KeyUsage:              x509.KeyUsageDigitalSignature,
		ExtKeyUsage:           []x509.ExtKeyUsage{x509.ExtKeyUsageServerAuth},
		BasicConstraintsValid: true,
		DNSNames:              plan.DNSNames,
		IPAddresses:           plan.IPs,
	}
	der, err := x509.CreateCertificate(rand.Reader, tmpl, tmpl, &key.PublicKey, key)
	if err != nil {
		return fmt.Errorf("create self-signed certificate: %w", err)
	}
	keyDER, err := x509.MarshalPKCS8PrivateKey(key)
	if err != nil {
		return fmt.Errorf("encode http tls key: %w", err)
	}
	if err := writeFileMode(plan.KeyPath, pem.EncodeToMemory(&pem.Block{Type: "PRIVATE KEY", Bytes: keyDER}), plan.KeyMode); err != nil {
		return err
	}
	return writeFileMode(plan.CertPath, pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der}), plan.CertMode)
}

func writeFileMode(path string, data []byte, mode fs.FileMode) error {
	if err := os.WriteFile(path, data, mode); err != nil {
		return fmt.Errorf("write %s: %w", path, err)
	}
	if err := os.Chmod(path, mode); err != nil {
		return fmt.Errorf("chmod %s: %w", path, err)
	}
	return nil
}

func fileExists(path string) bool {
	_, err := os.Stat(path)
	return err == nil || !errors.Is(err, fs.ErrNotExist)
}

// serviceCanRead reports whether the service account can read a file with the
// given mode and owner with Unix semantics: when it owns the file only the
// owner bit decides; otherwise, when it is the file's group, only the group
// bit decides; otherwise the other bit decides. Supplementary groups are not
// considered.
func serviceCanRead(mode fs.FileMode, fileUID, fileGID, svcUID, svcGID int) bool {
	switch {
	case fileUID == svcUID:
		return mode&0o400 != 0
	case fileGID == svcGID:
		return mode&0o040 != 0
	default:
		return mode&0o004 != 0
	}
}
