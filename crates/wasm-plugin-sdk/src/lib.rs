//! Minimal `no_std` Rust SDK for Dotterm WASM plugins (docs/10 §6.5).
//!
//! A plugin is a single `.wasm` module built for `wasm32-wasip1` (or
//! `wasm32-unknown-unknown`) with `crate-type = ["cdylib"]`. It has **zero
//! host imports**: no WASI filesystem, network, clock or secret capability is
//! exposed. All I/O happens through a small JSON ABI over linear memory:
//!
//! | Export | Signature | Meaning |
//! | --- | --- | --- |
//! | `dotterm_alloc` | `(len: i32) -> i32` | Allocate `len` bytes, return pointer (`0` = OOM) |
//! | `dotterm_dealloc` | `(ptr: i32, len: i32)` | Free a buffer returned by `dotterm_alloc` or `dotterm_invoke` |
//! | `dotterm_invoke` | `(req_ptr: i32, req_len: i32) -> i64` | Packed `(out_ptr as u64) \| ((out_len as u64) << 32)`; `out_ptr = 0` means invalid response |
//!
//! Request JSON: `{"action_id":"...","session_id":null,"args":{...},"payload":null}`.
//! Response JSON: `{"ok":true,"message":null,"data":...}` (≤ 64 KiB `data`).
//!
//! Use [`export_dotterm_plugin!`] to export the ABI for a handler function.

#![no_std]

extern crate alloc;

use alloc::collections::BTreeMap;
use alloc::string::String;
pub use core::alloc::{GlobalAlloc, Layout};
use serde::{Deserialize, Serialize};

/// Bounded allocator used by the WASM plugin; all linear memory is subject to
/// the Core-enforced `max_memory_bytes` cap.
#[cfg(target_arch = "wasm32")]
#[global_allocator]
pub static ALLOC: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

/// Panics / `unreachable!()` inside a plugin trap into the Wasmtime store and
/// are reported as `plugin_wasm_trap` without affecting Core.
#[cfg(target_arch = "wasm32")]
#[panic_handler]
fn wasm_panic(_info: &core::panic::PanicInfo) -> ! {
    core::arch::wasm32::unreachable()
}

// `no_std` wasm32 builds do not link compiler_builtins' `mem` routines; provide
// the small set of memory intrinsics rustc/lld may require.
#[cfg(target_arch = "wasm32")]
#[no_mangle]
pub unsafe extern "C" fn memcmp(a: *const core::ffi::c_void, b: *const core::ffi::c_void, n: usize) -> i32 {
    let a = a as *const u8;
    let b = b as *const u8;
    for i in 0..n {
        let x = *a.add(i);
        let y = *b.add(i);
        if x != y {
            return (x as i32) - (y as i32);
        }
    }
    0
}

#[cfg(target_arch = "wasm32")]
#[no_mangle]
pub unsafe extern "C" fn memcpy(dst: *mut core::ffi::c_void, src: *const core::ffi::c_void, n: usize) -> *mut core::ffi::c_void {
    let dst = dst as *mut u8;
    let src = src as *const u8;
    for i in 0..n {
        *dst.add(i) = *src.add(i);
    }
    dst as *mut core::ffi::c_void
}

#[cfg(target_arch = "wasm32")]
#[no_mangle]
pub unsafe extern "C" fn memset(dst: *mut core::ffi::c_void, val: i32, n: usize) -> *mut core::ffi::c_void {
    let dst = dst as *mut u8;
    for i in 0..n {
        *dst.add(i) = val as u8;
    }
    dst as *mut core::ffi::c_void
}

/// Maximum response message length accepted by Core.
pub const MAX_RESPONSE_BYTES: usize = 64 * 1024;

/// JSON action request passed by Core to a WASM plugin.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct ActionRequest {
    pub action_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub args: BTreeMap<String, String>,
    #[serde(default)]
    pub payload: Option<serde_json::Value>,
}

/// JSON action response returned by a WASM plugin.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ActionResponse {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

impl ActionResponse {
    pub fn ok(data: Option<serde_json::Value>) -> Self {
        Self { ok: true, message: None, data }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self { ok: false, message: Some(message.into()), data: None }
    }
}

/// Export the Dotterm WASM ABI for `handler`, a function with signature
/// `fn(ActionRequest) -> ActionResponse`.
///
/// ```ignore
/// use dotterm_wasm_plugin_sdk::{export_dotterm_plugin, ActionRequest, ActionResponse};
///
/// fn handle(req: ActionRequest) -> ActionResponse { ... }
/// export_dotterm_plugin!(handle);
/// ```
#[macro_export]
macro_rules! export_dotterm_plugin {
    ($handler:path) => {
        #[no_mangle]
        pub extern "C" fn dotterm_alloc(len: i32) -> i32 {
            if len <= 0 {
                return 0;
            }
            let Ok(layout) = $crate::Layout::from_size_align(len as usize, 1) else {
                return 0;
            };
            unsafe { $crate::GlobalAlloc::alloc(&$crate::ALLOC, layout) as i32 }
        }

        #[no_mangle]
        pub extern "C" fn dotterm_dealloc(ptr: i32, len: i32) {
            if ptr <= 0 || len <= 0 {
                return;
            }
            if let Ok(layout) = $crate::Layout::from_size_align(len as usize, 1) {
                unsafe { $crate::GlobalAlloc::dealloc(&$crate::ALLOC, ptr as *mut u8, layout) }
            }
        }

        #[no_mangle]
        pub extern "C" fn dotterm_invoke(req_ptr: i32, req_len: i32) -> i64 {
            if req_ptr <= 0 || req_len <= 0 {
                return 0;
            }
            let req_bytes = unsafe {
                core::slice::from_raw_parts(req_ptr as *const u8, req_len as usize)
            };
            let response = match $crate::serde_json::from_slice::<$crate::ActionRequest>(req_bytes) {
                Ok(req) => $handler(req),
                Err(_) => $crate::ActionResponse::failed("invalid action request JSON"),
            };
            let Ok(mut bytes) = $crate::serde_json::to_vec(&response) else {
                return 0;
            };
            if bytes.len() > $crate::MAX_RESPONSE_BYTES {
                return 0;
            }
            let ptr = unsafe {
                let layout = $crate::Layout::from_size_align(bytes.len().max(1), 1).unwrap();
                $crate::GlobalAlloc::alloc(&$crate::ALLOC, layout)
            };
            if ptr.is_null() { return 0; }
            let len = bytes.len();
            unsafe {
                core::ptr::copy_nonoverlapping(bytes.as_mut_ptr(), ptr, len);
            }
            (ptr as i64) | ((len as i64) << 32)
        }
    };
}

// Re-export items used by the macro so plugin crates need only this crate.
pub use serde_json;
