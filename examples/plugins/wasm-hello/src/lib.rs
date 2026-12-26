//! Example Dotterm WASM plugin: `greet` and `echo` actions (docs/10 §6.5).
//!
//! No WASI/host imports, no UI contributions. The SDK exports the minimal JSON
//! ABI (`dotterm_alloc` / `dotterm_dealloc` / `dotterm_invoke`) over linear
//! memory; Core executes this module inside Wasmtime with fuel, memory and
//! wall-clock limits.

#![no_std]

extern crate alloc;

use alloc::format;
use dotterm_wasm_plugin_sdk::{export_dotterm_plugin, ActionRequest, ActionResponse};
use serde_json::json;

fn handle(req: ActionRequest) -> ActionResponse {
    match req.action_id.as_str() {
        "greet" => {
            let name = req
                .args
                .get("name")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or("world");
            ActionResponse::ok(Some(json!({
                "message": format!("Hello, {name}!"),
                "from": "wasm-hello",
            })))
        }
        "echo" => {
            let text = req.args.get("text").cloned().unwrap_or_default();
            ActionResponse::ok(Some(json!({ "text": text })))
        }
        other => ActionResponse::failed(format!("unknown action '{other}'")),
    }
}

export_dotterm_plugin!(handle);
