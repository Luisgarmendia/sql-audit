use agent_core::{probe_endpoint, ClientError, TlsConfig};

#[tokio::test]
async fn probe_endpoint_installs_aws_lc_rs_process_default_before_loading_tls_files() {
    assert!(
        rustls::crypto::CryptoProvider::get_default().is_none(),
        "test must start without a process-default CryptoProvider"
    );

    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    let tls = TlsConfig {
        client_cert: missing.join("client.crt"),
        client_key: missing.join("client.key"),
        ca_cert: missing.join("ca.crt"),
        domain: Some("localhost".into()),
    };

    let err = probe_endpoint("https://127.0.0.1:9443", &tls)
        .await
        .expect_err("missing TLS files must fail after installing the provider");

    assert!(
        matches!(&err, ClientError::TlsFile { path, .. } if path.contains("ca.crt")),
        "unexpected error: {err}"
    );
    assert!(
        err.to_string().contains("read TLS file"),
        "unexpected error message: {err}"
    );
    assert!(
        rustls::crypto::CryptoProvider::get_default().is_some(),
        "open_channel must install the aws_lc_rs process-default provider before building TLS config"
    );
}
