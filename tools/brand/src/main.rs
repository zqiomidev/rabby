//! Brand source validation and whole-repository rename helper.
//!
//! `check` validates `crates/brand/src/lib.rs` against `Cargo.toml` workspace
//! metadata. `rename <DisplayName>` rewrites the display name, slug and env
//! prefix across text files and renames matching file paths.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

const BRAND_SOURCE: &str = "crates/brand/src/lib.rs";

struct Brand {
    display_name: String,
    slug: String,
    env_prefix: String,
    data_dir: String,
    repository: String,
    homepage: String,
    authors: String,
    description: String,
    keywords: String,
}

fn const_str(text: &str, name: &str) -> Option<String> {
    let needle = format!("pub const {name}: &str = \"");
    let start = text.find(&needle)? + needle.len();
    let end = text[start..].find('"')?;
    Some(text[start..start + end].to_string())
}

fn const_required(text: &str, name: &str) -> Result<String, String> {
    const_str(text, name).ok_or_else(|| format!("{BRAND_SOURCE} missing constant: {name}"))
}

impl Brand {
    fn parse(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        // DESCRIPTION is written across two lines; normalize whitespace/newlines
        // between the `=` and the string literal is not needed because all
        // other constants are single-line and DESCRIPTION is handled below.
        Ok(Self {
            display_name: const_required(&text, "DISPLAY_NAME")?,
            slug: const_required(&text, "SLUG")?,
            env_prefix: const_required(&text, "ENV_PREFIX")?,
            data_dir: const_required(&text, "DATA_DIR_NAME")?,
            repository: const_required(&text, "REPOSITORY")?,
            homepage: const_required(&text, "HOMEPAGE")?,
            authors: const_required(&text, "AUTHORS")?,
            description: parse_description(&text)?,
            keywords: const_required(&text, "KEYWORDS")?,
        })
    }

    fn validate(&self) -> Result<(), String> {
        if self.display_name.trim().is_empty() {
            return Err("display_name must not be empty".into());
        }
        if self.slug.is_empty()
            || !self
                .slug
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        {
            return Err("slug must be lowercase ASCII letters/digits/hyphen".into());
        }
        if self.env_prefix.is_empty()
            || !self
                .env_prefix
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
        {
            return Err("env_prefix must be uppercase ASCII letters/digits/underscore".into());
        }
        if self.data_dir != self.slug {
            return Err("DATA_DIR_NAME must match SLUG".into());
        }
        Ok(())
    }
}

fn parse_description(text: &str) -> Result<String, String> {
    let marker = "pub const DESCRIPTION: &str =";
    let start = text
        .find(marker)
        .ok_or_else(|| format!("{BRAND_SOURCE} missing constant: DESCRIPTION"))?
        + marker.len();
    let quote = text[start..]
        .find('"')
        .ok_or_else(|| "DESCRIPTION missing string literal".to_string())?
        + start;
    let end = text[quote + 1..]
        .find('"')
        .ok_or_else(|| "DESCRIPTION missing closing quote".to_string())?
        + quote
        + 1;
    Ok(text[quote + 1..end].to_string())
}

fn check_cargo(brand: &Brand) -> Result<(), String> {
    let text = fs::read_to_string("Cargo.toml").map_err(|e| format!("read Cargo.toml: {e}"))?;
    let expected = [
        format!("authors = [\"{}\"]", brand.authors),
        format!("repository = \"{}\"", brand.repository),
        format!("homepage = \"{}\"", brand.homepage),
        format!("description = \"{}\"", brand.description),
        format!(
            "keywords = [{}]",
            brand
                .keywords
                .split(',')
                .map(|k| format!("\"{}\"", k.trim()))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        format!("brand = \"{}\"", brand.display_name),
    ];
    for needle in expected {
        if !text.contains(&needle) {
            return Err(format!(
                "Cargo.toml is out of sync with {BRAND_SOURCE}; missing: {needle}"
            ));
        }
    }
    Ok(())
}

fn skip_dir(name: &str) -> bool {
    matches!(name, ".git" | "target" | "dist" | "node_modules")
}

fn collect_files(root: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(root).map_err(|e| format!("read {}: {e}", root.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("entry: {e}"))?;
        let path = entry.path();
        let meta = fs::symlink_metadata(&path).map_err(|e| format!("stat {}: {e}", path.display()))?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if !skip_dir(name) {
                collect_files(&path, out)?;
            }
        } else if meta.is_file() {
            out.push(path);
        }
    }
    Ok(())
}

fn replace_tokens(text: &str, pairs: &[(String, String)]) -> String {
    let mut matches: Vec<(usize, usize, usize)> = Vec::new();
    for (idx, (old, _)) in pairs.iter().enumerate() {
        if old.is_empty() {
            continue;
        }
        for (pos, _) in text.match_indices(old) {
            matches.push((pos, old.len(), idx));
        }
    }
    matches.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for (pos, len, idx) in matches {
        if pos < cursor {
            continue;
        }
        out.push_str(&text[cursor..pos]);
        out.push_str(&pairs[idx].1);
        cursor = pos + len;
    }
    out.push_str(&text[cursor..]);
    out
}

fn rename(brand: &Brand, new_display: &str) -> Result<(), String> {
    let new_slug: String = new_display
        .chars()
        .flat_map(|c| c.to_lowercase())
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    if new_slug.is_empty() {
        return Err("new name must contain ASCII letters/digits".into());
    }
    let new_env: String = new_slug
        .chars()
        .map(|c| if c == '-' { '_' } else { c.to_ascii_uppercase() })
        .collect();
    let mut pairs = vec![
        (brand.display_name.clone(), new_display.to_string()),
        (brand.env_prefix.clone(), new_env.clone()),
        (brand.slug.clone(), new_slug.clone()),
    ];
    if brand.data_dir != brand.slug {
        pairs.push((brand.data_dir.clone(), new_slug.clone()));
    }
    let mut files = Vec::new();
    collect_files(Path::new("."), &mut files)?;
    let mut changed = 0usize;
    let mut renamed_paths = Vec::new();
    for path in &files {
        let bytes = fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        if bytes.contains(&0) {
            continue;
        }
        let Ok(text) = String::from_utf8(bytes) else { continue };
        let next = replace_tokens(&text, &pairs);
        if next != text {
            fs::write(path, next).map_err(|e| format!("write {}: {e}", path.display()))?;
            changed += 1;
        }
        if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
            if name.contains(&brand.slug) && !name.contains(&new_slug) {
                let new_name = name.replace(&brand.slug, &new_slug);
                let target = path.with_file_name(new_name);
                renamed_paths.push((path.clone(), target));
            }
        }
    }
    for (from, to) in renamed_paths {
        fs::rename(&from, &to).map_err(|e| format!("rename {} -> {}: {e}", from.display(), to.display()))?;
    }
    println!("renamed brand -> {new_display} (slug {new_slug}, env {new_env}); files changed: {changed}");
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: brand-tool <show|check|rename <NewDisplayName>>");
        std::process::exit(2);
    }
    let brand = match Brand::parse(Path::new(BRAND_SOURCE)) {
        Ok(b) => b,
        Err(err) => {
            eprintln!("brand-tool: {err}");
            std::process::exit(1);
        }
    };
    let result = match args.as_slice() {
        [cmd] if cmd == "show" => {
            println!("display_name = {}", brand.display_name);
            println!("slug = {}", brand.slug);
            println!("env_prefix = {}", brand.env_prefix);
            println!("data_dir = {}", brand.data_dir);
            println!("repository = {}", brand.repository);
            Ok(())
        }
        [cmd] if cmd == "check" => brand.validate().and_then(|_| {
            check_cargo(&brand)?;
            println!("{BRAND_SOURCE} and Cargo.toml metadata are consistent");
            Ok(())
        }),
        [cmd, name] if cmd == "rename" => rename(&brand, name),
        _ => Err("usage: brand-tool <show|check|rename <NewDisplayName>>".into()),
    };
    if let Err(err) = result {
        eprintln!("brand-tool: {err}");
        std::process::exit(1);
    }
}
