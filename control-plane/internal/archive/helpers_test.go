package archive_test

import (
	"crypto/ed25519"
	"crypto/x509"
	"errors"
)

func x509ParsePKIX(der []byte) (ed25519.PublicKey, error) {
	pub, err := x509.ParsePKIXPublicKey(der)
	if err != nil {
		return nil, err
	}
	ed, ok := pub.(ed25519.PublicKey)
	if !ok {
		return nil, errors.New("not ed25519")
	}
	return ed, nil
}
