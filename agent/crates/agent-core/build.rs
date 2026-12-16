//! Generates the gRPC client/server code from the shared contract in `proto/`.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let proto = "../../../proto/audit/v1/audit.proto";
    // No system protoc is required: use the vendored binary.
    std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?);
    tonic_build::compile_protos(proto)?;
    println!("cargo:rerun-if-changed={proto}");

    println!("cargo:rerun-if-env-changed=SQLAUDIT_VERSION");
    let version = match std::env::var("SQLAUDIT_VERSION") {
        Ok(value) if !value.trim().is_empty() => value.trim().to_string(),
        _ => std::env::var("CARGO_PKG_VERSION")?,
    };
    println!("cargo:rustc-env=SQLAUDIT_VERSION={version}");
    Ok(())
}
