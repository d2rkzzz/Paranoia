fn main() {
    // Clean CI runs cargo test before the frontend build, so dist/ may not
    // exist yet and Tauri's context macro fails to compile. A placeholder
    // lets tests build; the real frontend build overwrites it for releases.
    let dist = std::path::Path::new("../dist");
    if !dist.join("index.html").exists() {
        let _ = std::fs::create_dir_all(dist);
        let _ = std::fs::write(dist.join("index.html"), "<!doctype html><title>Paranoia</title>");
    }
    tauri_build::build()
}
