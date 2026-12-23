fn main() {
    // Clean CI runs cargo test before the frontend build, so dist/ may not
    // exist yet and Tauri's context macro fails to compile. A placeholder
    // lets tests build; the real frontend build overwrites it for releases.
    let dist = std::path::Path::new("../dist");
    if !dist.join("index.html").exists() {
        let _ = std::fs::create_dir_all(dist);
        let _ = std::fs::write(dist.join("index.html"), "<!doctype html><title>Paranoia</title>");
    }
    tauri_build::build();

    // The Windows resource (icon, version, Common Controls v6 manifest) must
    // reach the lib unit-test binary too, or it dies at load with
    // STATUS_ENTRYPOINT_NOT_FOUND. Move it to a file every linking target
    // receives once, and leave an empty COFF where tauri-build's own
    // instruction points so binaries do not get it twice.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let out_dir = std::path::PathBuf::from(
            std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR for build scripts"),
        );
        let original = out_dir.join("resource.lib");
        if original.exists() {
            let resource = out_dir.join("paranoia-resource.lib");
            std::fs::copy(&original, &resource).expect("copy Windows resource");
            let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
            let machine: u16 = match arch.as_str() {
                "aarch64" => 0xAA64,
                "x86" => 0x014C,
                _ => 0x8664,
            };
            let mut empty = [0u8; 20];
            empty[0..2].copy_from_slice(&machine.to_le_bytes());
            std::fs::write(&original, empty).expect("empty Windows resource placeholder");
            println!("cargo:rustc-link-arg={}", resource.display());
        }
    }
}
