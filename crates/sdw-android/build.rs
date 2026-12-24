fn embed_version() {
    println!("cargo:rerun-if-env-changed=SDW_VERSION");
    let version = std::env::var("SDW_VERSION")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string());
    println!("cargo:rustc-env=SDW_APP_VERSION={version}");
}

fn main() {
    embed_version();
}
