//! Embeds the SQL Audit app icon into every Windows binary as the sole resource.
//!
//! Only the icon is declared: gpui already embeds its own application manifest, and a
//! second manifest resource would make the linker fail with CVT1100.

fn main() {
    println!("cargo:rerun-if-changed=../brand/sql-audit.ico");

    #[cfg(windows)]
    {
        use std::env;
        use std::fs;
        use std::path::PathBuf;

        let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR is set by cargo"));
        let rc_path = out_dir.join("sqlaudit-icon.rc");
        // rc.exe runs with the crate root (desktop/) as its working directory.
        fs::write(&rc_path, "IDI_ICON1 ICON \"../brand/sql-audit.ico\"\n")
            .expect("write icon resource script");
        embed_resource::compile_for(
            &rc_path,
            [
                "sql-audit-desktop",
                "sqlaudit-agent-setup",
                "sqlaudit-platform-setup",
            ],
            embed_resource::NONE,
        )
        .manifest_optional()
        .expect("compile Windows icon resource");
    }
}
