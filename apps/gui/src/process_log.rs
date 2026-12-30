//! Thin-client GUI process logging bootstrap (docs/08 §1).

use rabby_logging::{init_process_logging, ProcessLogging, ProcessLoggingOptions, PROCESS_LOG_GUI};

/// Install the GUI tracing subscriber (stderr + `rabby-gui.log`), then
/// initialize i18n for startup error dialogs.
pub fn init_gui() -> ProcessLogging {
    let logging = init_process_logging(ProcessLoggingOptions::new(PROCESS_LOG_GUI));
    crate::i18n::init();
    logging
}
