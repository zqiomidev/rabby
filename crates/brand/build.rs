use std::{env, fs, path::PathBuf};

fn parse_brand(path: &PathBuf) -> Vec<(String, String)> {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim().to_string();
        let mut value = value.trim().to_string();
        if value.starts_with('"') && value.ends_with('"') && value.len() >= 2 {
            value = value[1..value.len() - 1].to_string();
        }
        out.push((key, value));
    }
    out
}

fn get<'a>(entries: &'a [(String, String)], key: &str) -> &'a str {
    entries
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .unwrap_or_else(|| panic!("brand.toml missing required key: {key}"))
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let brand_path = manifest_dir.join("..").join("..").join("brand.toml");
    println!("cargo:rerun-if-changed={}", brand_path.display());
    let entries = parse_brand(&brand_path);

    let display = get(&entries, "display_name");
    let slug = get(&entries, "slug");
    let env_prefix = get(&entries, "env_prefix");
    let data_dir = get(&entries, "data_dir");
    let repository = get(&entries, "repository");
    let homepage = get(&entries, "homepage");
    let authors = get(&entries, "authors");
    let description = get(&entries, "description");
    let keywords = get(&entries, "keywords");

    let mut src = String::new();
    src.push_str("// Generated from repository-root brand.toml by crates/brand/build.rs.\n");
    for (name, value) in [
        ("DISPLAY_NAME", display),
        ("SLUG", slug),
        ("ENV_PREFIX", env_prefix),
        ("DATA_DIR_NAME", data_dir),
        ("REPOSITORY", repository),
        ("HOMEPAGE", homepage),
        ("AUTHORS", authors),
        ("DESCRIPTION", description),
        ("KEYWORDS", keywords),
    ] {
        src.push_str(&format!("pub const {name}: &str = {value:?};\n"));
    }
    let cli_bin = slug.to_string();
    let daemon_bin = format!("{slug}-daemon");
    let gui_bin = format!("{slug}-gui");
    let derived: [(&str, String); 9] = [
        ("CLI_BIN", cli_bin.clone()),
        ("CLI_BIN_EXE", format!("{cli_bin}.exe")),
        ("DAEMON_BIN", daemon_bin.clone()),
        ("DAEMON_BIN_EXE", format!("{daemon_bin}.exe")),
        ("GUI_BIN", gui_bin.clone()),
        ("GUI_BIN_EXE", format!("{gui_bin}.exe")),
        ("PIPE_BASE_NAME", slug.to_string()),
        ("KEYRING_SERVICE", slug.to_string()),
        ("USER_AGENT", slug.to_string()),
    ];
    for (name, value) in derived {
        src.push_str(&format!("pub const {name}: &str = {value:?};\n"));
    }
    for (name, value) in [
        ("PROJECT_DIR_NAME", format!(".{slug}")),
        ("PROJECT_PROFILES_DIR", format!(".{slug}/profiles")),
    ] {
        src.push_str(&format!("pub const {name}: &str = {value:?};\n"));
    }
    let env_suffixes = [
        "DATA_DIR",
        "PORTABLE",
        "SOCKET",
        "CORE",
        "GUI",
        "STATE_DIR",
        "LOG_DIR",
        "PLUGIN_ID",
        "PLUGIN_DIR",
        "PLUGIN_DIRS",
        "PLUGIN_API_VERSION",
        "NO_MCP_AUTOSTART",
        "SSH_CONFIG",
        "AUTO_DETECT",
        "WSL_LIST_VERBOSE",
        "DATA_PLANE",
        "GUI_PROBE_REPORT",
        "E2E_BIN_DIR",
        "EDITOR",
    ];
    for suffix in env_suffixes {
        let name = format!("ENV_{suffix}");
        let value = format!("{env_prefix}_{suffix}");
        src.push_str(&format!("pub const {name}: &str = {value:?};\n"));
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    fs::write(out_dir.join("brand.rs"), src).unwrap();
}
