//! Semantic tokens, ANSI palette and theme inheritance (`docs/07-theme-design.md`).
//!
//! A theme is a `kind: theme` Profile. GUI and terminal renderer consume the
//! same resolved token map; neither hardcodes colors.

mod color;
mod metrics;
mod theme;
mod tokens;

pub use color::Color;
pub use metrics::MetricsKey;
pub use theme::{
    AnsiPalette, ResolvedTheme, ThemeDef, ThemeError, ThemeMode, ThemeRegistry,
    GRAPHITE_DARK_YAML, MAX_INHERITANCE_DEPTH, PAPER_LIGHT_YAML,
};
pub use tokens::{AnsiColor, IconKey, TokenKey};
