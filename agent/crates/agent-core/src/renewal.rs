//! Agent client-certificate renewal (S5, T4c).
//!
//! The agent keeps its private key local: it generates a new ECDSA P-256 key
//! and a CSR, calls `RenewCertificate` over the existing mTLS channel, verifies
//! the returned leaf and atomically replaces the key and certificate files.

use crate::pb::RenewCertificateResponse;
use rcgen::{
    CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, Ia5String, IsCa,
    KeyPair, KeyUsagePurpose, SanType, PKCS_ECDSA_P256_SHA256,
};
use ring::signature::{UnparsedPublicKey, VerificationAlgorithm};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use x509_parser::certificate::X509Certificate;
use x509_parser::extensions::GeneralName;
use x509_parser::pem::{parse_x509_pem, Pem};

/// Remaining lifetime at which renewal is attempted (30 days).
pub const RENEWAL_WINDOW: Duration = Duration::from_secs(30 * 24 * 60 * 60);
/// Check cadence for certificate renewal (24 hours).
pub const RENEWAL_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);
/// Maximum positive jitter added to the check cadence (1 hour).
pub const RENEWAL_CHECK_JITTER: Duration = Duration::from_secs(60 * 60);
/// Timeout of the `RenewCertificate` RPC.
pub const RENEWAL_TIMEOUT: Duration = Duration::from_secs(30);

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Renewal failures; messages never include key material or CSR bodies.
#[derive(Debug, thiserror::Error)]
pub enum RenewalError {
    #[error("read {path}: {source}")]
    Read {
        path: String,
        #[source]
        source: io::Error,
    },
    #[error("write {path}: {source}")]
    Write {
        path: String,
        #[source]
        source: io::Error,
    },
    #[error("invalid local certificate: {0}")]
    LocalCertificate(&'static str),
    #[error("identity is invalid for a certificate request")]
    InvalidIdentity,
    #[error("key generation failed")]
    KeyGeneration,
    #[error("certificate request generation failed")]
    CsrGeneration,
    #[error("invalid renewal response: {0}")]
    InvalidResponse(&'static str),
    #[error("install task failed")]
    Task,
}

impl RenewalError {
    /// Stable, secret-free category for logs.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Read { .. } => "read_failed",
            Self::Write { .. } => "write_failed",
            Self::LocalCertificate(_) => "invalid_local_certificate",
            Self::InvalidIdentity => "invalid_identity",
            Self::KeyGeneration => "key_generation_failed",
            Self::CsrGeneration => "csr_generation_failed",
            Self::InvalidResponse(_) => "invalid_response",
            Self::Task => "install_task_failed",
        }
    }
}

/// Identity and expiry parsed from the local client certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientCertificate {
    pub identity: String,
    pub not_after: SystemTime,
}

/// Freshly generated private key (never logged) and its public key.
#[derive(Clone)]
pub struct NewKey {
    key_pem: Vec<u8>,
    public_key_der: Vec<u8>,
}

impl NewKey {
    pub fn key_pem(&self) -> &[u8] {
        &self.key_pem
    }

    pub fn public_key_der(&self) -> &[u8] {
        &self.public_key_der
    }
}

/// Verified renewal material ready to be installed.
#[derive(Clone)]
pub struct ValidatedRenewal {
    cert_pem: Vec<u8>,
    chain_pem: Vec<u8>,
}

struct ParsedCert {
    common_name: String,
    uri_sans: Vec<String>,
    not_after_unix: i64,
    spki_raw: Vec<u8>,
}

/// Owned certificate fields needed to verify a signature chain without holding
/// a borrow on the PEM buffer.
struct CertMaterial {
    raw: Vec<u8>,
    subject: Vec<u8>,
    issuer: Vec<u8>,
    tbs: Vec<u8>,
    signature: Vec<u8>,
    signature_algorithm: String,
    public_key: Vec<u8>,
    curve: Option<String>,
    is_ca: bool,
}

fn cert_material(cert: &X509Certificate<'_>) -> CertMaterial {
    let public_key = cert.public_key();
    let curve = public_key
        .algorithm
        .parameters
        .as_ref()
        .and_then(|parameters| parameters.as_oid().ok())
        .map(|oid| oid.to_id_string());
    CertMaterial {
        raw: cert.as_raw().to_vec(),
        subject: cert.subject().as_raw().to_vec(),
        issuer: cert.issuer().as_raw().to_vec(),
        tbs: cert.tbs_certificate.as_ref().to_vec(),
        signature: cert.signature_value.data.to_vec(),
        signature_algorithm: cert.signature_algorithm.algorithm.to_id_string(),
        public_key: public_key.subject_public_key.data.to_vec(),
        curve,
        is_ca: cert.is_ca(),
    }
}

fn material_from_pem(pem: &[u8]) -> Result<CertMaterial, &'static str> {
    let (_, block) = parse_x509_pem(pem).map_err(|_| "not a PEM certificate")?;
    if block.label != "CERTIFICATE" {
        return Err("PEM block is not a certificate");
    }
    let cert = block
        .parse_x509()
        .map_err(|_| "malformed X.509 certificate")?;
    Ok(cert_material(&cert))
}

fn parse_certificates(pem: &[u8]) -> Result<Vec<CertMaterial>, &'static str> {
    let mut out = Vec::new();
    for block in Pem::iter_from_buffer(pem) {
        let block = block.map_err(|_| "malformed PEM certificate")?;
        if block.label != "CERTIFICATE" {
            return Err("PEM block is not a certificate");
        }
        let cert = block
            .parse_x509()
            .map_err(|_| "malformed X.509 certificate")?;
        out.push(cert_material(&cert));
    }
    Ok(out)
}

fn verification_algorithm(
    child: &CertMaterial,
    issuer: &CertMaterial,
) -> Option<&'static dyn VerificationAlgorithm> {
    use ring::signature::{
        ECDSA_P256_SHA256_ASN1, ECDSA_P256_SHA384_ASN1, ECDSA_P384_SHA256_ASN1,
        ECDSA_P384_SHA384_ASN1, ED25519, RSA_PKCS1_2048_8192_SHA256, RSA_PKCS1_2048_8192_SHA384,
        RSA_PKCS1_2048_8192_SHA512,
    };
    match child.signature_algorithm.as_str() {
        "1.2.840.10045.4.3.2" => match issuer.curve.as_deref() {
            Some("1.2.840.10045.3.1.7") => Some(&ECDSA_P256_SHA256_ASN1),
            Some("1.3.132.0.34") => Some(&ECDSA_P384_SHA256_ASN1),
            _ => None,
        },
        "1.2.840.10045.4.3.3" => match issuer.curve.as_deref() {
            Some("1.2.840.10045.3.1.7") => Some(&ECDSA_P256_SHA384_ASN1),
            Some("1.3.132.0.34") => Some(&ECDSA_P384_SHA384_ASN1),
            _ => None,
        },
        "1.2.840.113549.1.1.11" => Some(&RSA_PKCS1_2048_8192_SHA256),
        "1.2.840.113549.1.1.12" => Some(&RSA_PKCS1_2048_8192_SHA384),
        "1.2.840.113549.1.1.13" => Some(&RSA_PKCS1_2048_8192_SHA512),
        "1.3.101.112" => Some(&ED25519),
        _ => None,
    }
}

fn verify_signed_by(child: &CertMaterial, issuer: &CertMaterial) -> bool {
    if child.issuer != issuer.subject {
        return false;
    }
    let Some(algorithm) = verification_algorithm(child, issuer) else {
        return false;
    };
    UnparsedPublicKey::new(algorithm, &issuer.public_key)
        .verify(&child.tbs, &child.signature)
        .is_ok()
}

fn chains_to_roots(
    cert: &CertMaterial,
    intermediates: &[CertMaterial],
    roots: &[CertMaterial],
    visited: &mut [bool],
) -> bool {
    for root in roots {
        if cert.raw == root.raw || verify_signed_by(cert, root) {
            return true;
        }
    }
    for (index, intermediate) in intermediates.iter().enumerate() {
        if visited[index] || !intermediate.is_ca {
            continue;
        }
        if verify_signed_by(cert, intermediate) {
            visited[index] = true;
            let verified = chains_to_roots(intermediate, intermediates, roots, visited);
            visited[index] = false;
            if verified {
                return true;
            }
        }
    }
    false
}

fn identity_uri(identity: &str) -> String {
    format!("sqlaudit://agent/{identity}")
}

fn validate_identity(identity: &str) -> Result<(), RenewalError> {
    if identity.trim() != identity
        || identity.is_empty()
        || identity.len() > 64
        || identity
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '?' | '#' | '%'))
    {
        return Err(RenewalError::InvalidIdentity);
    }
    Ok(())
}

/// Returns true when the certificate expires within the renewal window or is
/// already expired.
pub fn renewal_needed(now: SystemTime, not_after: SystemTime) -> bool {
    match not_after.duration_since(now) {
        Ok(remaining) => remaining <= RENEWAL_WINDOW,
        Err(_) => true,
    }
}

/// Returns a check delay in `[24h, 25h]` derived from `seed`.
pub fn renewal_check_delay(seed: u64) -> Duration {
    let max_secs = RENEWAL_CHECK_JITTER.as_secs();
    RENEWAL_CHECK_INTERVAL + Duration::from_secs(seed % (max_secs + 1))
}

fn parse_certificate(pem: &[u8]) -> Result<ParsedCert, &'static str> {
    let (_, block) = parse_x509_pem(pem).map_err(|_| "not a PEM certificate")?;
    if block.label != "CERTIFICATE" {
        return Err("PEM block is not a certificate");
    }
    let cert = block
        .parse_x509()
        .map_err(|_| "malformed X.509 certificate")?;
    let mut cns = cert
        .subject()
        .iter_common_name()
        .filter_map(|attr| attr.as_str().ok());
    let common_name = cns.next().ok_or("certificate has no common name")?;
    if cns.next().is_some() {
        return Err("certificate has multiple common names");
    }
    let common_name = common_name.to_string();
    if common_name.is_empty() {
        return Err("certificate has an empty common name");
    }
    let uri_sans = cert
        .subject_alternative_name()
        .map_err(|_| "malformed subject alternative name")?
        .map(|san| {
            san.value
                .general_names
                .iter()
                .filter_map(|name| match name {
                    GeneralName::URI(uri) => Some(uri.to_string()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(ParsedCert {
        common_name,
        uri_sans,
        not_after_unix: cert.validity().not_after.timestamp(),
        spki_raw: cert.public_key().raw.to_vec(),
    })
}

fn check_identity(cert: &ParsedCert) -> Result<String, &'static str> {
    let expected = identity_uri(&cert.common_name);
    if cert.uri_sans.len() != 1 || cert.uri_sans[0] != expected {
        return Err("certificate identity SAN missing or does not match common name");
    }
    Ok(cert.common_name.clone())
}

/// Parses the local client certificate's identity (CN plus matching URI SAN)
/// and NotAfter.
pub fn parse_client_certificate(pem: &[u8]) -> Result<ClientCertificate, RenewalError> {
    let cert = parse_certificate(pem).map_err(RenewalError::LocalCertificate)?;
    let identity = check_identity(&cert).map_err(RenewalError::LocalCertificate)?;
    let not_after = UNIX_EPOCH
        .checked_add(Duration::from_secs(
            u64::try_from(cert.not_after_unix).map_err(|_| {
                RenewalError::LocalCertificate("certificate expiry is before the Unix epoch")
            })?,
        ))
        .ok_or(RenewalError::LocalCertificate(
            "certificate expiry is out of range",
        ))?;
    Ok(ClientCertificate {
        identity,
        not_after,
    })
}

/// Generates a new local ECDSA P-256 key and a CSR for `identity` with only
/// the allowed client-auth extensions.
pub fn generate_csr(identity: &str) -> Result<(NewKey, Vec<u8>), RenewalError> {
    validate_identity(identity)?;
    let key =
        KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).map_err(|_| RenewalError::KeyGeneration)?;
    let uri = identity_uri(identity);
    let ia5 = Ia5String::try_from(uri.as_str()).map_err(|_| RenewalError::InvalidIdentity)?;
    let mut params = CertificateParams::default();
    let mut dn = DistinguishedName::new();
    dn.push(DnType::CommonName, identity);
    params.distinguished_name = dn;
    params.subject_alt_names = vec![SanType::URI(ia5)];
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    params.is_ca = IsCa::NoCa;
    let request = params
        .serialize_request(&key)
        .map_err(|_| RenewalError::CsrGeneration)?;
    let csr_pem = request
        .pem()
        .map_err(|_| RenewalError::CsrGeneration)?
        .into_bytes();
    let new_key = NewKey {
        key_pem: key.serialize_pem().into_bytes(),
        public_key_der: key.public_key_der(),
    };
    Ok((new_key, csr_pem))
}

fn verify_renewal_chain(
    cert_pem: &[u8],
    chain_pem: &[u8],
    trusted_ca_pem: &[u8],
) -> Result<Option<Vec<u8>>, &'static str> {
    let trusted_roots = parse_certificates(trusted_ca_pem)?;
    if trusted_roots.is_empty() {
        return Err("trusted CA is not a PEM certificate");
    }
    if trusted_roots.iter().any(|root| !root.is_ca) {
        return Err("trusted CA is not a CA certificate");
    }
    let leaf = material_from_pem(cert_pem)?;
    let chain = if chain_pem.iter().all(|b| b.is_ascii_whitespace()) {
        Vec::new()
    } else {
        let chain = parse_certificates(chain_pem)?;
        if chain.is_empty() {
            return Err("certificate chain contains no certificate");
        }
        chain
    };
    for cert in &chain {
        let mut visited = vec![false; chain.len()];
        if !chains_to_roots(cert, &chain, &trusted_roots, &mut visited) {
            return Err("certificate chain does not verify against the trusted CA");
        }
    }
    let mut visited = vec![false; chain.len()];
    if !chains_to_roots(&leaf, &chain, &trusted_roots, &mut visited) {
        return Err("certificate does not chain to the trusted CA");
    }
    if !chain.is_empty() && chain.iter().all(|cert| cert.is_ca) {
        Ok(Some(chain_pem.to_vec()))
    } else {
        Ok(None)
    }
}

/// Verifies a `RenewCertificate` response against the identity and new key.
pub fn validate_renewal_response(
    identity: &str,
    new_key: &NewKey,
    response: &RenewCertificateResponse,
) -> Result<ValidatedRenewal, RenewalError> {
    let cert =
        parse_certificate(&response.certificate_pem).map_err(RenewalError::InvalidResponse)?;
    if cert.common_name != identity {
        return Err(RenewalError::InvalidResponse("identity mismatch"));
    }
    check_identity(&cert).map_err(RenewalError::InvalidResponse)?;
    if cert.spki_raw != new_key.public_key_der() {
        return Err(RenewalError::InvalidResponse("public key mismatch"));
    }
    if cert.not_after_unix != response.not_after_unix {
        return Err(RenewalError::InvalidResponse("not_after mismatch"));
    }
    if !response.chain_pem.iter().all(|b| b.is_ascii_whitespace())
        && parse_certificates(&response.chain_pem)
            .map_err(RenewalError::InvalidResponse)?
            .is_empty()
    {
        return Err(RenewalError::InvalidResponse(
            "certificate chain contains no certificate",
        ));
    }
    Ok(ValidatedRenewal {
        cert_pem: response.certificate_pem.clone(),
        chain_pem: response.chain_pem.clone(),
    })
}

fn temp_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "renewal".into());
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    target.with_file_name(format!(".{name}.tmp-{}-{counter}", std::process::id()))
}

fn stage_file(target: &Path, bytes: &[u8], mode: u32) -> Result<PathBuf, RenewalError> {
    let tmp = temp_path(target);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    let mut file = options.open(&tmp).map_err(|source| RenewalError::Write {
        path: tmp.display().to_string(),
        source,
    })?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(source) = written {
        let _ = fs::remove_file(&tmp);
        return Err(RenewalError::Write {
            path: tmp.display().to_string(),
            source,
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(source) = fs::set_permissions(&tmp, fs::Permissions::from_mode(mode)) {
            let _ = fs::remove_file(&tmp);
            return Err(RenewalError::Write {
                path: tmp.display().to_string(),
                source,
            });
        }
    }
    Ok(tmp)
}

#[cfg(unix)]
fn existing_mode(path: &Path, default: u32) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(path)
        .map(|meta| meta.permissions().mode() & 0o777)
        .unwrap_or(default)
}

#[cfg(not(unix))]
fn existing_mode(_path: &Path, _default: u32) -> u32 {
    0
}

#[cfg(unix)]
fn sync_dir(path: &Path) {
    if let Some(parent) = path.parent() {
        if let Ok(dir) = std::fs::File::open(parent) {
            let _ = dir.sync_all();
        }
    }
}

#[cfg(not(unix))]
fn sync_dir(_path: &Path) {}

fn restore_file(target: &Path, old: Option<&[u8]>, mode: u32) -> Result<(), RenewalError> {
    match old {
        Some(bytes) => {
            let tmp = stage_file(target, bytes, mode)?;
            if let Err(source) = fs::rename(&tmp, target) {
                let _ = fs::remove_file(&tmp);
                return Err(RenewalError::Write {
                    path: target.display().to_string(),
                    source,
                });
            }
            sync_dir(target);
            Ok(())
        }
        None => match fs::remove_file(target) {
            Ok(()) => Ok(()),
            Err(source) if source.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(source) => Err(RenewalError::Write {
                path: target.display().to_string(),
                source,
            }),
        },
    }
}

fn install_blocking(
    client_cert: &Path,
    client_key: &Path,
    ca_cert: &Path,
    key_pem: &[u8],
    cert_pem: &[u8],
    chain_pem: &[u8],
) -> Result<(), RenewalError> {
    let old_key = fs::read(client_key).map_err(|source| RenewalError::Read {
        path: client_key.display().to_string(),
        source,
    })?;
    let old_cert = fs::read(client_cert).map_err(|source| RenewalError::Read {
        path: client_cert.display().to_string(),
        source,
    })?;
    let old_ca = match fs::read(ca_cert) {
        Ok(bytes) => Some(bytes),
        Err(source) if source.kind() == io::ErrorKind::NotFound => None,
        Err(source) => {
            return Err(RenewalError::Read {
                path: ca_cert.display().to_string(),
                source,
            })
        }
    };
    let trusted_ca = old_ca
        .as_deref()
        .ok_or(RenewalError::InvalidResponse("trusted CA is missing"))?;
    let chain_ca_pem = verify_renewal_chain(cert_pem, chain_pem, trusted_ca)
        .map_err(RenewalError::InvalidResponse)?;
    let old_key_mode = existing_mode(client_key, 0o600);
    let cert_mode = existing_mode(client_cert, 0o644);
    let ca_mode = existing_mode(ca_cert, 0o644);
    let ca_update = match chain_ca_pem {
        Some(chain) if old_ca.as_deref() != Some(chain.as_slice()) => Some(chain),
        _ => None,
    };

    let key_tmp = stage_file(client_key, key_pem, 0o600)?;
    let cert_tmp = match stage_file(client_cert, cert_pem, cert_mode) {
        Ok(tmp) => tmp,
        Err(error) => {
            let _ = fs::remove_file(&key_tmp);
            return Err(error);
        }
    };
    let ca_tmp = match ca_update.as_deref() {
        Some(bytes) => match stage_file(ca_cert, bytes, ca_mode) {
            Ok(tmp) => Some(tmp),
            Err(error) => {
                let _ = fs::remove_file(&key_tmp);
                let _ = fs::remove_file(&cert_tmp);
                return Err(error);
            }
        },
        None => None,
    };

    let mut plan: Vec<(&Path, &Path, Option<&[u8]>, u32)> = vec![
        (client_key, &key_tmp, Some(&old_key), old_key_mode),
        (client_cert, &cert_tmp, Some(&old_cert), cert_mode),
    ];
    if let Some(tmp) = ca_tmp.as_deref() {
        plan.push((ca_cert, tmp, old_ca.as_deref(), ca_mode));
    }

    let mut installed: Vec<(&Path, Option<&[u8]>, u32)> = Vec::new();
    for (target, tmp, old, mode) in plan {
        match fs::rename(tmp, target) {
            Ok(()) => installed.push((target, old, mode)),
            Err(source) => {
                let _ = fs::remove_file(tmp);
                let mut rollback_failed = false;
                for (restored_target, old_bytes, old_mode) in installed.into_iter().rev() {
                    if restore_file(restored_target, old_bytes, old_mode).is_err() {
                        rollback_failed = true;
                    }
                }
                let _ = fs::remove_file(&key_tmp);
                let _ = fs::remove_file(&cert_tmp);
                if let Some(tmp) = ca_tmp.as_deref() {
                    let _ = fs::remove_file(tmp);
                }
                if rollback_failed {
                    return Err(RenewalError::Task);
                }
                return Err(RenewalError::Write {
                    path: target.display().to_string(),
                    source,
                });
            }
        }
    }
    sync_dir(client_key);
    sync_dir(client_cert);
    sync_dir(ca_cert);
    Ok(())
}

/// Stages and atomically installs the new key, certificate and (when it is a
/// different CA) chain; keeps the old files on any failure.
pub async fn install_renewal(
    client_cert: &Path,
    client_key: &Path,
    ca_cert: &Path,
    new_key: &NewKey,
    validated: &ValidatedRenewal,
) -> Result<(), RenewalError> {
    let client_cert = client_cert.to_path_buf();
    let client_key = client_key.to_path_buf();
    let ca_cert = ca_cert.to_path_buf();
    let key_pem = new_key.key_pem.clone();
    let cert_pem = validated.cert_pem.clone();
    let chain_pem = validated.chain_pem.clone();
    tokio::task::spawn_blocking(move || {
        install_blocking(
            &client_cert,
            &client_key,
            &ca_cert,
            &key_pem,
            &cert_pem,
            &chain_pem,
        )
    })
    .await
    .map_err(|_| RenewalError::Task)?
}

#[cfg(test)]
mod tests {
    use super::{
        renewal_check_delay, renewal_needed, RENEWAL_CHECK_INTERVAL, RENEWAL_CHECK_JITTER,
        RENEWAL_WINDOW,
    };
    use std::time::{Duration, SystemTime};

    #[test]
    fn renewal_only_when_thirty_days_or_less_remain() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        assert!(!renewal_needed(
            now,
            now + RENEWAL_WINDOW + Duration::from_secs(1)
        ));
        assert!(renewal_needed(now, now + RENEWAL_WINDOW));
        assert!(renewal_needed(
            now,
            now + RENEWAL_WINDOW - Duration::from_secs(1)
        ));
        assert!(renewal_needed(now, now));
        assert!(renewal_needed(now, now - Duration::from_secs(1)));
    }

    #[test]
    fn check_delay_stays_between_24_and_25_hours() {
        assert_eq!(renewal_check_delay(0), RENEWAL_CHECK_INTERVAL);
        let max = RENEWAL_CHECK_INTERVAL + RENEWAL_CHECK_JITTER;
        assert_eq!(renewal_check_delay(RENEWAL_CHECK_JITTER.as_secs()), max);
        for seed in [1, 42, 3_599, 3_600, 3_601, u64::MAX, u64::MAX / 3] {
            let delay = renewal_check_delay(seed);
            assert!(
                delay >= RENEWAL_CHECK_INTERVAL,
                "delay too short: {delay:?}"
            );
            assert!(delay <= max, "delay too long: {delay:?}");
        }
    }
}
