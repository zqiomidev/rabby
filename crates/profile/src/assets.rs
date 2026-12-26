//! Shared icon asset validation (Profiles and plugin icon contributions).
//!
//! Kept in `dotterm-profile` so the Profile Registry and the Plugin SDK use
//! one safe-SVG policy (docs/04 §4, docs/11 §6.4).

/// Maximum accepted custom icon / plugin SVG asset size (bytes).
pub const MAX_CUSTOM_ICON_BYTES: u64 = 64 * 1024;

/// Safe custom icon pack file stem (`[A-Za-z0-9_-]{1,64}`).
pub fn is_valid_custom_icon_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Validate a custom SVG icon: bounded size, root `<svg>`, and no active content
/// (scripts, event handlers, external references, foreignObject/iframe/image,
/// doctype/entity, CSS style blocks, data: or javascript: URLs).
pub fn is_safe_svg(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_CUSTOM_ICON_BYTES as usize {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if !(lower.starts_with("<svg") || lower.starts_with("<?xml")) {
        return false;
    }
    if !lower.contains("<svg") || !lower.ends_with("</svg>") {
        return false;
    }
    // Exactly one root <svg> document (reject trailing/duplicate roots).
    if lower.matches("<svg").count() != 1 || lower.matches("</svg>").count() != 1 {
        return false;
    }
    const FORBIDDEN: &[&str] = &[
        "<!doctype",
        "<!entity",
        "<script",
        "<foreignobject",
        "<iframe",
        "<embed",
        "<object",
        "<image",
        "<style",
        "javascript:",
        "data:",
        "href",
        "xlink:",
        "style=",
        "url(",
        "expression(",
    ];
    if FORBIDDEN.iter().any(|token| lower.contains(token)) {
        return false;
    }
    // Reject inline event handlers (`onload=`, `onclick=`, ...), allowing
    // whitespace around `=` and arbitrary attribute spacing.
    let bytes = lower.as_bytes();
    let mut i = 0;
    while i + 2 < bytes.len() {
        let boundary = i == 0 || matches!(bytes[i - 1], b' ' | b'\t' | b'\r' | b'\n' | b'/' | b'<' | b'>');
        if boundary && bytes[i] == b'o' && bytes[i + 1] == b'n' {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j].is_ascii_alphabetic() {
                j += 1;
            }
            if j > i + 2 {
                let mut k = j;
                while k < bytes.len() && bytes[k].is_ascii_whitespace() {
                    k += 1;
                }
                if k < bytes.len() && bytes[k] == b'=' {
                    return false;
                }
            }
        }
        i += 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_svg_policy_rejects_active_content() {
        assert!(is_safe_svg(r#"<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0"/></svg>"#));
        assert!(!is_safe_svg("<script>alert(1)</script>"));
        assert!(!is_safe_svg(r#"<svg><a xlink:href="https://evil">x</a></svg>"#));
        assert!(!is_safe_svg(r#"<svg><path style="fill:red"/></svg>"#));
        assert!(!is_safe_svg(r#"<svg onload="alert(1)"><path/></svg>"#));
        assert!(!is_safe_svg(r#"<svg><!DOCTYPE svg><path/></svg>"#));
        assert!(!is_safe_svg("<svg><path/></svg><svg></svg>"));
    }

    #[test]
    fn custom_icon_names_are_bounded() {
        assert!(is_valid_custom_icon_name("logo-1_a"));
        assert!(!is_valid_custom_icon_name(""));
        assert!(!is_valid_custom_icon_name("../evil"));
        assert!(!is_valid_custom_icon_name("a/b"));
        assert!(!is_valid_custom_icon_name(&"x".repeat(65)));
    }
}
