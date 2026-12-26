//! Test PKI: a throwaway CA that signs server and client certificates.
#![allow(dead_code)]

use agent_core::TlsConfig;
use rcgen::{
    BasicConstraints, Certificate, CertificateParams, DistinguishedName, DnType,
    ExtendedKeyUsagePurpose, Ia5String, IsCa, KeyPair, KeyUsagePurpose, PublicKeyData, SanType,
    SignatureAlgorithm, PKCS_ECDSA_P256_SHA256,
};
use std::path::Path;
use tonic::transport::{Certificate as TonicCert, Identity, ServerTlsConfig};
use x509_parser::certification_request::X509CertificationRequest;
use x509_parser::pem::parse_x509_pem;
use x509_parser::prelude::FromDer;
use x509_parser::time::ASN1Time;

pub struct Pki {
    cert: Certificate,
    key: KeyPair,
}

fn identity_uri(identity: &str) -> String {
    format!("sqlaudit://agent/{identity}")
}

fn identity_params(identity: &str, not_after_unix: Option<i64>) -> CertificateParams {
    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, identity);
    params.distinguished_name = dn;
    params.subject_alt_names = vec![SanType::URI(
        Ia5String::try_from(identity_uri(identity).as_str()).unwrap(),
    )];
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    params.is_ca = IsCa::NoCa;
    if let Some(ts) = not_after_unix {
        params.not_after = ASN1Time::from_timestamp(ts).unwrap().to_datetime();
    }
    params
}

struct CsrPublicKey {
    raw: Vec<u8>,
    alg: &'static SignatureAlgorithm,
}

impl PublicKeyData for CsrPublicKey {
    fn der_bytes(&self) -> &[u8] {
        &self.raw
    }

    fn algorithm(&self) -> &SignatureAlgorithm {
        self.alg
    }
}

impl Pki {
    pub fn new() -> Self {
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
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
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
        let mut params =
            CertificateParams::new(sans.iter().map(ToString::to_string).collect::<Vec<_>>())
                .unwrap();
        params.extended_key_usages = vec![eku];
        let cert = params.signed_by(&key, &self.cert, &self.key).unwrap();
        (cert.pem(), key.serialize_pem())
    }

    /// Issues a client certificate carrying the agent identity (CN + URI SAN).
    pub fn issue_client(&self, identity: &str, not_after_unix: Option<i64>) -> (String, String) {
        let key = KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap();
        let params = identity_params(identity, not_after_unix);
        let cert = params.signed_by(&key, &self.cert, &self.key).unwrap();
        (cert.pem(), key.serialize_pem())
    }

    /// Signs a CSR for `identity` with the requested public key; returns (cert PEM, CA PEM).
    pub fn sign_csr(&self, csr_pem: &str, identity: &str, not_after_unix: i64) -> (String, String) {
        let (_, pem) = parse_x509_pem(csr_pem.as_bytes()).expect("CSR PEM");
        let (_, csr) = X509CertificationRequest::from_der(&pem.contents).expect("CSR DER");
        let raw = csr
            .certification_request_info
            .subject_pki
            .subject_public_key
            .data
            .to_vec();
        let public_key = CsrPublicKey {
            raw,
            alg: &PKCS_ECDSA_P256_SHA256,
        };
        let params = identity_params(identity, Some(not_after_unix));
        let cert = params
            .signed_by(&public_key, &self.cert, &self.key)
            .unwrap();
        (cert.pem(), self.ca_pem())
    }

    /// mTLS server settings: this CA's server cert, client certs must chain to this CA.
    pub fn server_tls(&self) -> ServerTlsConfig {
        // tonic enables rustls/ring, tiberius enables rustls/aws_lc_rs: set one process default.
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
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
        let (cert, key) = client_from.issue_client("inst-1", None);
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

    /// Writes identity-bearing client files for renewal tests.
    pub fn client_files_identity(
        dir: &Path,
        client_from: &Pki,
        trust: &Pki,
        identity: &str,
        not_after_unix: Option<i64>,
    ) -> TlsConfig {
        let (cert, key) = client_from.issue_client(identity, not_after_unix);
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
