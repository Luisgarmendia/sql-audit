//! Generates the gRPC client/server code from the shared contract in `proto/`.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let proto = "../../../proto/audit/v1/audit.proto";
    // No system protoc is required: use the vendored binary.
    std::env::set_var("PROTOC", protoc_bin_vendored::protoc_bin_path()?);
    tonic_build::compile_protos(proto)?;
    println!("cargo:rerun-if-changed={proto}");
    Ok(())
}
