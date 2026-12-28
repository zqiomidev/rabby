//! Brand source validation and whole-repository rename helper.
//!
//! `check` validates `brand.toml` against `Cargo.toml` workspace metadata.
//! `rename <DisplayName>` rewrites the display name, slug and env prefix across
//! text files, renames matching file paths, and updates `brand.toml` itself.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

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

impl Brand {
    fn parse(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        let map: Vec<(String, String)> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| {
                let mut v = v.trim().to_string();
                if v.starts_with('"') && v.ends_with('"') && v.len() >= 2 {
                    v = v[1..v.len() - 1].to_string();
                }
                (k.trim().to_string(), v)
            })
            .collect();
        let get = |k: &str| -> Result<String, String> {
            map.iter()
                .find(|(key, _)| key == k)
                .map(|(_, v)| v.clone())
                .ok_or_else(|| format!("brand.toml missing key: {k}"))
        };
        Ok(Self {
            display_name: get("display_name")?,
            slug: get("slug")?,
            env_prefix: get("env_prefix")?,
            data_dir: get("data_dir")?,
            repository: get("repository")?,
            homepage: get("homepage")?,
            authors: get("authors")?,
            description: get("description")?,
            keywords: get("keywords")?,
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
            return Err("data_dir must match slug".into());
        }
        Ok(())
    }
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
                "Cargo.toml is out of sync with brand.toml; missing: {needle}"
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
    let pairs = vec![
        (brand.display_name.clone(), new_display.to_string()),
        (brand.env_prefix.clone(), new_env.clone()),
        (brand.slug.clone(), new_slug.clone()),
        (brand.data_dir.clone(), new_slug.clone()),
    ];
    let mut files = Vec::new();
    collect_files(Path::new("."), &mut files)?;
    let mut changed = 0usize;
    let mut renamed_paths = Vec::new();
    for path in &files {
        if path.ends_with("brand.toml") {
            continue;
        }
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
    let mut brand_text = fs::read_to_string("brand.toml").map_err(|e| format!("read brand.toml: {e}"))?;
    brand_text = replace_tokens(&brand_text, &pairs);
    fs::write("brand.toml", brand_text).map_err(|e| format!("write brand.toml: {e}"))?;
    println!("renamed brand -> {new_display} (slug {new_slug}, env {new_env}); files changed: {changed}");
    Ok(())
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: brand-tool <show|check|rename <NewDisplayName>>");
        std::process::exit(2);
    }
    let brand = match Brand::parse(Path::new("brand.toml")) {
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
            println!("brand.toml and Cargo.toml metadata are consistent");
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
