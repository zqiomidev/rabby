//! GPUI bindings for the Profile editor built on `gpui-base`'s `EditorState`:
//! YAML syntax highlighter, theme-driven highlight resolver, context-aware
//! completion and hover providers, and diagnostics mapping.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui::{App, Context, FontStyle, FontWeight, HighlightStyle, Hsla, SharedString, Task, Window};
use gpui_kit::base::input::language_config::{IndentationRules, LanguageConfig};
use gpui_kit::base::input::{
    set_language_config, CompletionProvider, Diagnostic as EditorDiagnostic, DiagnosticColors,
    DiagnosticSeverity, EditorState, FoldRange, HighlightStyleResolver, HoverProvider,
    InputEditorStyle, InputEdit, InputHighlighter, Position, Rope, RopeExt as _,
};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionItemKind, CompletionResponse, Hover,
    HoverContents, MarkupContent, MarkupKind,
};
use regex::Regex;
use dotterm_theme::{Color, ResolvedTheme, TokenKey};

use crate::editor_logic::{self, DiagnosticView, KnownIds};

pub fn to_hsla(color: Color) -> Hsla {
    let rgba = gpui::Rgba {
        r: f32::from(color.r) / 255.0,
        g: f32::from(color.g) / 255.0,
        b: f32::from(color.b) / 255.0,
        a: 1.0,
    };
    rgba.into()
}

pub fn to_hsla_alpha(color: Color, alpha: f32) -> Hsla {
    let mut rgba = gpui::Rgba {
        r: f32::from(color.r) / 255.0,
        g: f32::from(color.g) / 255.0,
        b: f32::from(color.b) / 255.0,
        a: 1.0,
    };
    rgba.a = alpha.clamp(0.0, 1.0);
    rgba.into()
}

/// Install YAML editing defaults (2-space smart indent) once at startup.
pub fn configure_editor_languages(cx: &mut App) {
    let increase = Regex::new(r":\s*$|-\s*$").expect("yaml indent regex");
    let decrease = Regex::new(r"^\u{0}$").expect("never-match regex");
    set_language_config(
        "yaml",
        LanguageConfig::default().indentation_rules(IndentationRules::new(increase, decrease)),
        cx,
    );
}

/// Resolve semantic token names to concrete theme colors.
#[derive(Clone)]
pub struct ProfileHighlightResolver {
    styles: HashMap<&'static str, HighlightStyle>,
}

impl ProfileHighlightResolver {
    pub fn from_theme(theme: &ResolvedTheme) -> Self {
        let mut styles = HashMap::new();
        let color_style = |key: TokenKey| HighlightStyle {
            color: Some(to_hsla(theme.token(key))),
            ..Default::default()
        };
        styles.insert("key", HighlightStyle {
            color: Some(to_hsla(theme.token(TokenKey::SyntaxKey))),
            font_weight: Some(FontWeight::MEDIUM),
            ..Default::default()
        });
        styles.insert("string", color_style(TokenKey::SyntaxString));
        styles.insert("number", color_style(TokenKey::SyntaxNumber));
        styles.insert("comment", HighlightStyle {
            color: Some(to_hsla(theme.token(TokenKey::SyntaxComment))),
            font_style: Some(FontStyle::Italic),
            ..Default::default()
        });
        styles.insert("punctuation", color_style(TokenKey::SyntaxPunctuation));
        styles.insert("secret", HighlightStyle {
            color: Some(to_hsla(theme.token(TokenKey::SyntaxSecret))),
            font_weight: Some(FontWeight::MEDIUM),
            underline: Some(gpui::UnderlineStyle {
                thickness: gpui::px(1.0),
                color: Some(to_hsla(theme.token(TokenKey::SyntaxSecret))),
                wavy: false,
            }),
            ..Default::default()
        });
        styles.insert("invalid", HighlightStyle {
            color: Some(to_hsla(theme.token(TokenKey::SyntaxInvalid))),
            underline: Some(gpui::UnderlineStyle {
                thickness: gpui::px(1.0),
                color: Some(to_hsla(theme.token(TokenKey::SyntaxInvalid))),
                wavy: true,
            }),
            ..Default::default()
        });
        Self { styles }
    }
}

impl HighlightStyleResolver for ProfileHighlightResolver {
    fn style(&self, name: &str) -> Option<HighlightStyle> {
        let style = self.styles.get(name)?;
        Some(style.clone())
    }
}

/// Build the editor style (colors, selection, diagnostics, highlights) from a
/// resolved theme. Re-applied on every runtime theme switch.
pub fn editor_style(theme: &ResolvedTheme) -> InputEditorStyle {
    InputEditorStyle {
        foreground: to_hsla(theme.token(TokenKey::TextPrimary)),
        muted_foreground: to_hsla(theme.token(TokenKey::TextMuted)),
        background: to_hsla(theme.token(TokenKey::BgTerminal)),
        border: to_hsla(theme.token(TokenKey::BorderSubtle)),
        selection: to_hsla_alpha(theme.token(TokenKey::BgSelection), 0.55),
        caret: to_hsla(theme.token(TokenKey::AccentPrimary)),
        diagnostics: DiagnosticColors {
            error: to_hsla(theme.token(TokenKey::StatusDanger)),
            warning: to_hsla(theme.token(TokenKey::StatusWarning)),
            info: to_hsla(theme.token(TokenKey::StatusInfo)),
            hint: to_hsla(theme.token(TokenKey::TextMuted)),
        },
        highlight_styles: Arc::new(ProfileHighlightResolver::from_theme(theme)),
        editor_invisible: Some(to_hsla(theme.token(TokenKey::TextMuted))),
        editor_active_line: Some(to_hsla_alpha(theme.token(TokenKey::BgHover), 0.55)),
        editor_gutter_background: Some(to_hsla(theme.token(TokenKey::BgSurface))),
        fold_icon_renderer: None,
    }
}

/// Token-based YAML highlighter for `gpui-base` code editor mode.
pub struct ProfileHighlighter {
    tokens: Vec<editor_logic::Token>,
}

impl ProfileHighlighter {
    pub fn new() -> Self {
        Self { tokens: Vec::new() }
    }
}

impl InputHighlighter for ProfileHighlighter {
    fn language(&self) -> SharedString {
        SharedString::from("yaml")
    }

    fn update(
        &mut self,
        _edit: Option<InputEdit>,
        text: &Rope,
        _folding: bool,
        _window: &mut Window,
        _cx: &mut Context<EditorState>,
    ) {
        let source = text.to_string();
        self.tokens = editor_logic::tokenize(&source);
    }

    fn styles(
        &self,
        range: &Range<usize>,
        resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        editor_logic::token_runs(&self.tokens, range.clone())
            .into_iter()
            .map(|(run, kind)| {
                let style = kind
                    .and_then(|kind| resolver.style(kind.name()))
                    .unwrap_or_default();
                (run, style)
            })
            .collect()
    }

    fn fold_ranges(&self, text: &Rope) -> Vec<FoldRange> {
        let source = text.to_string();
        editor_logic::fold_ranges(&source)
            .into_iter()
            .filter(|f| f.start_line < f.end_line)
            .map(|f| FoldRange::new(f.start_line, f.end_line))
            .collect()
    }
}

/// Context-aware completion provider backed by `editor_logic`.
pub struct ProfileCompletionProvider {
    pub known: KnownIds,
}

impl CompletionProvider for ProfileCompletionProvider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _trigger: CompletionContext,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let source = text.to_string();
        let entries = editor_logic::completion_entries(&source, offset, &self.known);
        let items: Vec<CompletionItem> = entries
            .into_iter()
            .map(|entry| CompletionItem {
                label: entry.label,
                detail: (!entry.detail.is_empty()).then_some(entry.detail),
                kind: Some(CompletionItemKind::VALUE),
                ..Default::default()
            })
            .collect();
        Task::ready(Ok(CompletionResponse::Array(items)))
    }

    fn is_completion_trigger(&self, _offset: usize, new_text: &str, _cx: &mut App) -> bool {
        new_text
            .chars()
            .last()
            .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '/'))
    }
}

/// Hover documentation provider backed by `editor_logic`.
pub struct ProfileHoverProvider;

impl HoverProvider for ProfileHoverProvider {
    fn hover(
        &self,
        text: &Rope,
        offset: usize,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Task<anyhow::Result<Option<Hover>>> {
        let source = text.to_string();
        let hover = editor_logic::hover_markdown(&source, offset).map(|markdown| Hover {
            contents: HoverContents::Markup(MarkupContent {
                kind: MarkupKind::Markdown,
                value: markdown,
            }),
            range: None,
        });
        Task::ready(Ok(hover))
    }
}

/// Push merged diagnostics into the editor's squiggle/text-decoration set.
pub fn apply_editor_diagnostics(
    state: &mut EditorState,
    views: &[DiagnosticView],
    cx: &mut Context<EditorState>,
) {
    let text = state.text().clone();
    let max_line = text.lines_len().saturating_sub(1) as u32;
    let Some(set) = state.diagnostics_mut() else {
        return;
    };
    set.reset(&text);
    for view in views {
        let severity = match view.severity.as_str() {
            "error" => DiagnosticSeverity::Error,
            "warning" => DiagnosticSeverity::Warning,
            "info" => DiagnosticSeverity::Info,
            _ => DiagnosticSeverity::Hint,
        };
        // Core diagnostics may refer to a newer/older revision than the current
        // buffer; clamp positions so the rope lookup never goes out of bounds.
        let line = view.line.min(max_line);
        let end_line = view.end_line.max(view.line).min(max_line);
        let start = Position::new(line, view.column);
        let mut end = Position::new(end_line, view.end_column);
        if end <= start {
            end = Position::new(start.line, start.character.saturating_add(1));
        }
        let diagnostic = EditorDiagnostic::new(start..end, view.message.clone())
            .with_severity(severity)
            .with_code(view.code.clone())
            .with_source(view.source.clone());
        set.push(diagnostic);
    }
    cx.notify();
}
