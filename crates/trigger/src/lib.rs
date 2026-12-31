//! Shared trigger engine for Rabby terminal-output automation.
//!
//! This crate is deliberately free of Core/GUI/session dependencies so that
//! the exact same pattern compilation, scanner, escape parser and test-match
//! path are used by the session runtime, Core compiler and GUI editor.
//!
//! Trigger rules are declarative: when terminal output matches a rule's
//! pattern, the engine expands the rule's send template (escapes first, then
//! capture variables) into text/delay steps. The caller (Terminal Actor) is
//! responsible for scheduling writes asynchronously and re-checking enabled
//! state before each step.

pub mod pattern;
pub mod presets;
pub mod scanner;
pub mod send;

pub use pattern::{CompiledPattern, CompileError, PatternInfo, MAX_PATTERN_CHARS};
pub use presets::{preset, TriggerPreset, TRIGGER_PRESETS};
pub use scanner::{
    test_match, validate_rule_spec, CaptureEntry, TestMatch, TriggerCaptures, TriggerCompileError,
    TriggerHit, TriggerRuleSpec, TriggerScanner, MAX_BUFFER_BYTES, MAX_DELAY_MS,
};
pub use send::{parse_send, SendStep, SendTemplate, SendToken};

/// True when `pattern` contains at least one non-whitespace character. Used by
/// the editor to reject blank patterns without rejecting intentional spaces.
pub fn pattern_has_content(pattern: &str) -> bool {
    !pattern.is_empty() && !pattern.trim().is_empty()
}
