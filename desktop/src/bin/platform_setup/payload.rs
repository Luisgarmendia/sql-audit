//! Host installer payload: `<exe bytes><zip><u64 LE zip length><"SQLAUPT1">`.

use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use sql_audit_desktop::i18n;

pub const MAGIC: &[u8; 8] = b"SQLAUPT1";
pub const TRAILER_LEN: u64 = 16;

#[derive(Debug, PartialEq, Eq)]
pub enum PayloadError {
    /// No trailer: a dev build, or a plain setup binary.
    Missing,
    /// Trailer present but the declared length does not fit the file.
    Truncated,
    Io(String),
}

impl std::fmt::Display for PayloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PayloadError::Missing => {
                write!(f, "{}", i18n::t("platform_setup.payload.missing"))
            }
            PayloadError::Truncated => {
                write!(f, "{}", i18n::t("platform_setup.payload.truncated"))
            }
            PayloadError::Io(e) => write!(
                f,
                "{}",
                i18n::t_fmt("platform_setup.payload.read_failed", &[("error", e)])
            ),
        }
    }
}

/// Validates the trailer and returns the payload length.
pub fn parse_trailer(trailer: &[u8; 16], total_len: u64) -> Result<u64, PayloadError> {
    if &trailer[8..] != MAGIC {
        return Err(PayloadError::Missing);
    }
    let len = u64::from_le_bytes(trailer[..8].try_into().unwrap());
    if len == 0 || len > total_len.saturating_sub(TRAILER_LEN) {
        return Err(PayloadError::Truncated);
    }
    Ok(len)
}

pub fn read_payload<R: Read + Seek>(r: &mut R) -> Result<Vec<u8>, PayloadError> {
    let io = |e: std::io::Error| PayloadError::Io(e.to_string());
    let total = r.seek(SeekFrom::End(0)).map_err(io)?;
    if total < TRAILER_LEN {
        return Err(PayloadError::Missing);
    }
    r.seek(SeekFrom::End(-(TRAILER_LEN as i64))).map_err(io)?;
    let mut trailer = [0u8; 16];
    r.read_exact(&mut trailer).map_err(io)?;
    let len = parse_trailer(&trailer, total)?;
    r.seek(SeekFrom::Start(total - TRAILER_LEN - len))
        .map_err(io)?;
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf).map_err(io)?;
    Ok(buf)
}

pub fn read_own_payload() -> Result<Vec<u8>, PayloadError> {
    let exe = std::env::current_exe().map_err(|e| PayloadError::Io(e.to_string()))?;
    let mut file = std::fs::File::open(exe).map_err(|e| PayloadError::Io(e.to_string()))?;
    read_payload(&mut file)
}

/// Extracts the ZIP into `dir`; entries escaping `dir` are rejected.
pub fn extract(zip_bytes: &[u8], dir: &Path) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).map_err(|e| {
        let msg = i18n::t_fmt(
            "platform_setup.payload.bad_zip",
            &[("error", &e.to_string())],
        );
        crate::log::fail(&msg);
        msg
    })?;
    crate::log::info(i18n::t_fmt(
        "platform_setup.payload.archive",
        &[
            ("entries", &archive.len().to_string()),
            ("dir", &dir.display().to_string()),
        ],
    ));
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        let rel = entry.enclosed_name().ok_or_else(|| {
            let path = format!("{:?}", entry.name_raw());
            let msg = i18n::t_fmt("platform_setup.payload.unsafe_path", &[("path", &path)]);
            crate::log::fail(&msg);
            msg
        })?;
        let size = entry.size();
        let target = dir.join(&rel);
        if entry.is_dir() {
            crate::log::info(i18n::t_fmt(
                "platform_setup.payload.dir",
                &[
                    ("path", &rel.display().to_string()),
                    ("size", &size.to_string()),
                    ("target", &target.display().to_string()),
                ],
            ));
            std::fs::create_dir_all(&target).map_err(|e| {
                let msg = i18n::t_fmt(
                    "platform_setup.payload.cannot_create_dir",
                    &[
                        ("dir", &target.display().to_string()),
                        ("error", &e.to_string()),
                    ],
                );
                crate::log::fail(&msg);
                msg
            })?;
            continue;
        }
        crate::log::info(i18n::t_fmt(
            "platform_setup.payload.entry",
            &[
                ("path", &rel.display().to_string()),
                ("size", &size.to_string()),
                ("target", &target.display().to_string()),
            ],
        ));
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = std::fs::File::create(&target).map_err(|e| {
            let msg = i18n::t_fmt(
                "platform_setup.payload.cannot_create",
                &[
                    ("path", &target.display().to_string()),
                    ("error", &e.to_string()),
                ],
            );
            crate::log::fail(&msg);
            msg
        })?;
        std::io::copy(&mut entry, &mut out).map_err(|e| {
            let msg = i18n::t_fmt(
                "platform_setup.payload.cannot_extract",
                &[
                    ("path", &target.display().to_string()),
                    ("error", &e.to_string()),
                ],
            );
            crate::log::fail(&msg);
            msg
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn installer(stub: &[u8], payload: &[u8]) -> Vec<u8> {
        let mut v = stub.to_vec();
        v.extend_from_slice(payload);
        v.extend_from_slice(&(payload.len() as u64).to_le_bytes());
        v.extend_from_slice(MAGIC);
        v
    }

    #[test]
    fn reads_valid_payload() {
        let bytes = installer(b"MZ-stub", b"zipdata");
        assert_eq!(read_payload(&mut Cursor::new(bytes)).unwrap(), b"zipdata");
    }

    #[test]
    fn wrong_magic_is_missing() {
        let mut bytes = installer(b"stub", b"zip");
        let n = bytes.len();
        bytes[n - 1] = b'2';
        assert_eq!(
            read_payload(&mut Cursor::new(bytes)),
            Err(PayloadError::Missing)
        );
    }

    #[test]
    fn missing_payload_message_is_exact() {
        assert_eq!(
            PayloadError::Missing.to_string(),
            "This setup has no payload — it is the bare stub. Download the real installer from the SQL Audit console (Instances -> Prepare agent -> Download installer)."
        );
    }

    #[test]
    fn short_or_plain_file_is_missing() {
        assert_eq!(
            read_payload(&mut Cursor::new(b"tiny".to_vec())),
            Err(PayloadError::Missing)
        );
        assert_eq!(
            read_payload(&mut Cursor::new(vec![0u8; 64])),
            Err(PayloadError::Missing)
        );
    }

    #[test]
    fn declared_length_beyond_file_is_truncated() {
        let mut bytes = b"abc".to_vec();
        bytes.extend_from_slice(&100u64.to_le_bytes());
        bytes.extend_from_slice(MAGIC);
        assert_eq!(
            read_payload(&mut Cursor::new(bytes)),
            Err(PayloadError::Truncated)
        );
    }

    #[test]
    fn zero_length_is_truncated() {
        let bytes = installer(b"stub", b"");
        assert_eq!(
            read_payload(&mut Cursor::new(bytes)),
            Err(PayloadError::Truncated)
        );
    }
}
