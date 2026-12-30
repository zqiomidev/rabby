/// Pending multiline clipboard paste awaiting user confirmation. Intentionally
/// not `Debug` (contains clipboard text) and never logged.
#[derive(Clone)]
pub(crate) struct PasteConfirm {
    /// Session that was active when the paste was requested; re-validated
    /// before sending after confirmation.
    pub session_id: String,
    /// Normalized, untrimmed paste text (sent verbatim on confirm).
    pub text: String,
    /// Bounded UI preview (first 1000 chars, line breaks shown as `\n`).
    pub preview: String,
    /// Number of lines in `text`.
    pub line_count: usize,
}

