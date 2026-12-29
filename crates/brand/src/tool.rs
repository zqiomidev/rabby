//! Brand source validation and whole-repository rename helper.
//!
//! This module lives inside the `rabby-brand` library so the repository does
//! not need a separate `brand-tool` binary target. `check` validates
//! `crates/brand/src/lib.rs` against `Cargo.toml` workspace metadata;
//! `rename` rewrites the display name, slug and env prefix across text files
//! and renames matching file paths.

use std::{
    fs,
    path::{Path, PathBuf},
};

const BRAND_SOURCE: &str = "crates/brand/src/lib.rs";

/// Parsed brand constants from `crates/brand/src/lib.rs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Brand {
    pub display_name: String,
    pub slug: String,
    pub env_prefix: String,
    pub data_dir: String,
    pub repository: String,
    pub homepage: String,
    pub authors: String,
    pub description: String,
    pub keywords: String,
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
    /// Parse brand constants from `crates/brand/src/lib.rs` under `root`.
    pub fn parse(root: &Path) -> Result<Self, String> {
        let path = root.join(BRAND_SOURCE);
        let text = fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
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

    /// Basic structural validation of the parsed brand constants.
    pub fn validate(&self) -> Result<(), String> {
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

fn check_cargo(root: &Path, brand: &Brand) -> Result<(), String> {
    let path = root.join("Cargo.toml");
    let text = fs::read_to_string(&path).map_err(|e| format!("read {}: {e}", path.display()))?;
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

/// Validate brand constants against `Cargo.toml` metadata under `root`.
pub fn check(root: &Path) -> Result<(), String> {
    let brand = Brand::parse(root)?;
    brand.validate()?;
    check_cargo(root, &brand)
}

/// Render a human-readable summary of the brand constants under `root`.
pub fn show(root: &Path) -> Result<String, String> {
    let brand = Brand::parse(root)?;
    Ok(format!(
        "display_name = {}\nslug = {}\nenv_prefix = {}\ndata_dir = {}\nrepository = {}\n",
        brand.display_name,
        brand.slug,
        brand.env_prefix,
        brand.data_dir,
        brand.repository
    ))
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

/// Rewrite the whole repository under `root` to a new display name.
///
/// Returns a one-line summary of the rename result.
pub fn rename(root: &Path, new_display: &str) -> Result<String, String> {
    let brand = Brand::parse(root)?;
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
    collect_files(root, &mut files)?;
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
    Ok(format!(
        "renamed brand -> {new_display} (slug {new_slug}, env {new_env}); files changed: {changed}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .canonicalize()
            .expect("workspace root")
    }

    #[test]
    fn cargo_metadata_matches_brand_constants() {
        let root = workspace_root();
        check(&root).expect("crates/brand/src/lib.rs and Cargo.toml metadata are consistent");
        let summary = show(&root).expect("brand summary");
        assert!(summary.contains("display_name = Rabby"));
        assert!(summary.contains("slug = rabby"));
    }

    #[test]
    fn brand_constants_validate() {
        let brand = Brand::parse(&workspace_root()).expect("brand constants");
        brand.validate().expect("valid brand constants");
    }
}
