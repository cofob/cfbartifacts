fn main() {
    println!("cargo:rerun-if-changed=web/dist");
    if !std::path::Path::new("web/dist/index.html").exists() {
        println!("cargo:warning=Build the web UI with cd web && npm ci && npm run build");
        std::fs::create_dir_all("web/dist").expect("web assets directory");
    }
}
