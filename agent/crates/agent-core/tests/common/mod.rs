//! Test PKI: a throwaway CA that signs server and client certificates.
#![allow(dead_code)]

use agent_core::TlsConfig;
use rcgen::{
    BasicConstraints, Certificate, CertificateParams, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    KeyUsagePurpose,
};
use std::path::Path;
use tonic::transport::{Certificate as TonicCert, Identity, ServerTlsConfig};

pub struct Pki {
    cert: Certificate,
    key: KeyPair,
}

impl Pki {
    pub fn new() -> Self {
        let key = KeyPair::generate().unwrap();
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let cert = params.self_signed(&key).unwrap();
        Self { cert, key }
    }

    pub fn ca_pem(&self) -> String {
        self.cert.pem()
    }

    /// Issues a leaf certificate; returns (cert PEM, key PEM).
    pub fn issue(&self, sans: &[&str], eku: ExtendedKeyUsagePurpose) -> (String, String) {
        let key = KeyPair::generate().unwrap();
        let mut params =
            CertificateParams::new(sans.iter().map(ToString::to_string).collect::<Vec<_>>())
                .unwrap();
        params.extended_key_usages = vec![eku];
        let cert = params.signed_by(&key, &self.cert, &self.key).unwrap();
        (cert.pem(), key.serialize_pem())
    }

    /// mTLS server settings: this CA's server cert, client certs must chain to this CA.
    pub fn server_tls(&self) -> ServerTlsConfig {
        let (cert, key) = self.issue(
            &["localhost", "127.0.0.1"],
            ExtendedKeyUsagePurpose::ServerAuth,
        );
        ServerTlsConfig::new()
            .identity(Identity::from_pem(cert, key))
            .client_ca_root(TonicCert::from_pem(self.ca_pem()))
    }

    /// Writes client.crt, client.key and ca.crt into `dir` and returns the matching config.
    /// `client_from` signs the client cert, `trust` provides the ca.crt root.
    pub fn client_files(dir: &Path, client_from: &Pki, trust: &Pki) -> TlsConfig {
        let (cert, key) = client_from.issue(&["inst-1"], ExtendedKeyUsagePurpose::ClientAuth);
        let cfg = TlsConfig {
            client_cert: dir.join("client.crt"),
            client_key: dir.join("client.key"),
            ca_cert: dir.join("ca.crt"),
            domain: Some("localhost".into()),
        };
        std::fs::write(&cfg.client_cert, cert).unwrap();
        std::fs::write(&cfg.client_key, key).unwrap();
        std::fs::write(&cfg.ca_cert, trust.ca_pem()).unwrap();
        cfg
    }
}
