/// Embeds OAuth client credentials (from the git-ignored dev-config.toml
/// next to the repo root, or GOOGLE_*/OUTLOOK_* env vars) into the binary
/// at compile time via cargo:rustc-env. This is what lets an *installed*
/// build refresh tokens without a dev-config file beside the exe. The
/// secret never enters git — it only flows dev-config.toml -> binary.
fn embed_oauth_config() {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default();
    let config_path = std::path::Path::new(&manifest_dir)
        .join("..")
        .join("dev-config.toml");
    println!("cargo:rerun-if-changed={}", config_path.display());
    for key in [
        "GOOGLE_CLIENT_ID",
        "GOOGLE_CLIENT_SECRET",
        "OUTLOOK_CLIENT_ID",
        "OUTLOOK_CLIENT_SECRET",
    ] {
        println!("cargo:rerun-if-env-changed={key}");
    }

    let text = std::fs::read_to_string(&config_path).unwrap_or_default();
    let from_file = |key: &str| -> String {
        for line in text.lines() {
            let line = line.trim();
            if let Some((k, v)) = line.split_once('=') {
                if k.trim() == key {
                    return v.trim().trim_matches('"').trim_matches('\'').to_string();
                }
            }
        }
        String::new()
    };

    // (env var at build time, dev-config key, rustc-env name)
    let mappings = [
        ("GOOGLE_CLIENT_ID", "google_client_id", "ONEMAIL_GOOGLE_CLIENT_ID"),
        (
            "GOOGLE_CLIENT_SECRET",
            "google_client_secret",
            "ONEMAIL_GOOGLE_CLIENT_SECRET",
        ),
        ("OUTLOOK_CLIENT_ID", "outlook_client_id", "ONEMAIL_OUTLOOK_CLIENT_ID"),
        (
            "OUTLOOK_CLIENT_SECRET",
            "outlook_client_secret",
            "ONEMAIL_OUTLOOK_CLIENT_SECRET",
        ),
    ];
    for (env_key, file_key, rustc_env) in mappings {
        let from_env = std::env::var(env_key).unwrap_or_default();
        let value = if !from_env.trim().is_empty() {
            from_env
        } else {
            from_file(file_key)
        };
        if !value.trim().is_empty() {
            println!("cargo:rustc-env={rustc_env}={value}");
        }
    }
}

fn main() {
    embed_oauth_config();
    tauri_build::build()
}
