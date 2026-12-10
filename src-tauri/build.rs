fn main() {
    println!("cargo:rerun-if-changed=tauri.conf.json");
    if let Ok(raw) = std::fs::read_to_string("tauri.conf.json") {
        if let Some(ver) = raw.lines().find_map(|line| {
            let trimmed = line.trim();
            let rest = trimmed.strip_prefix("\"version\"")?;
            let rest = rest.trim_start().strip_prefix(':')?;
            let rest = rest.trim_start().strip_prefix('"')?;
            let end = rest.find('"')?;
            Some(&rest[..end])
        }) {
            println!("cargo:rustc-env=AH_APP_VERSION={ver}");
        }
    }
    tauri_build::build()
}