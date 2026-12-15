//! Agent configuration from flags and environment (flags win over env over defaults).

use anyhow::{bail, Context, Result};
use std::path::PathBuf;

const DEFAULT_CONTROLD_ADDR: &str = "http://127.0.0.1:50051";
const DEFAULT_INSTANCE_ID: &str = "mock-instance";
const DEFAULT_BUFFER_PATH: &str = "audit-buffer.dat";
const DEFAULT_BUFFER_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Runtime settings of the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub controld_addr: String,
    pub instance_id: String,
    pub buffer_path: PathBuf,
    pub buffer_max_bytes: u64,
}

impl Config {
    /// Parses `args` (without the program name) and `env`, a lookup of env vars.
    ///
    /// Flags: `--controld-addr`, `--instance-id`, `--buffer-path`, `--buffer-max-bytes`.
    /// Env: `SQLAUDIT_CONTROLD_ADDR`, `SQLAUDIT_INSTANCE_ID`, `SQLAUDIT_BUFFER_PATH`,
    /// `SQLAUDIT_BUFFER_MAX_BYTES`.
    pub fn parse(
        args: impl IntoIterator<Item = String>,
        env: impl Fn(&str) -> Option<String>,
    ) -> Result<Self> {
        let mut controld_addr = env("SQLAUDIT_CONTROLD_ADDR");
        let mut instance_id = env("SQLAUDIT_INSTANCE_ID");
        let mut buffer_path = env("SQLAUDIT_BUFFER_PATH");
        let mut max_bytes = env("SQLAUDIT_BUFFER_MAX_BYTES");

        let mut args = args.into_iter();
        while let Some(flag) = args.next() {
            let slot = match flag.as_str() {
                "--controld-addr" => &mut controld_addr,
                "--instance-id" => &mut instance_id,
                "--buffer-path" => &mut buffer_path,
                "--buffer-max-bytes" => &mut max_bytes,
                other => bail!("unknown argument: {other}"),
            };
            *slot = Some(
                args.next()
                    .with_context(|| format!("missing value for {flag}"))?,
            );
        }

        let instance_id = instance_id.unwrap_or_else(|| DEFAULT_INSTANCE_ID.into());
        if instance_id.trim().is_empty() {
            bail!("instance id must not be empty");
        }
        let buffer_max_bytes = match max_bytes {
            Some(v) => v
                .parse()
                .context("buffer max bytes must be a positive integer")?,
            None => DEFAULT_BUFFER_MAX_BYTES,
        };
        if buffer_max_bytes == 0 {
            bail!("buffer max bytes must be greater than zero");
        }
        Ok(Self {
            controld_addr: controld_addr.unwrap_or_else(|| DEFAULT_CONTROLD_ADDR.into()),
            instance_id,
            buffer_path: buffer_path
                .unwrap_or_else(|| DEFAULT_BUFFER_PATH.into())
                .into(),
            buffer_max_bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str], env: &[(&str, &str)]) -> Result<Config> {
        Config::parse(args.iter().map(ToString::to_string), |k| {
            env.iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_string())
        })
    }

    #[test]
    fn defaults() {
        let c = parse(&[], &[]).unwrap();
        assert_eq!(c.controld_addr, "http://127.0.0.1:50051");
        assert_eq!(c.instance_id, "mock-instance");
        assert_eq!(c.buffer_max_bytes, 64 * 1024 * 1024);
    }

    #[test]
    fn flags_override_env() {
        let c = parse(
            &["--instance-id", "from-flag", "--buffer-max-bytes", "10"],
            &[
                ("SQLAUDIT_INSTANCE_ID", "from-env"),
                ("SQLAUDIT_CONTROLD_ADDR", "http://h:1"),
            ],
        )
        .unwrap();
        assert_eq!(c.instance_id, "from-flag");
        assert_eq!(c.controld_addr, "http://h:1");
        assert_eq!(c.buffer_max_bytes, 10);
    }

    #[test]
    fn invalid_input_is_rejected() {
        assert!(parse(&["--nope"], &[]).is_err());
        assert!(parse(&["--instance-id"], &[]).is_err());
        assert!(parse(&["--instance-id", " "], &[]).is_err());
        assert!(parse(&["--buffer-max-bytes", "abc"], &[]).is_err());
        assert!(parse(&["--buffer-max-bytes", "0"], &[]).is_err());
    }
}
