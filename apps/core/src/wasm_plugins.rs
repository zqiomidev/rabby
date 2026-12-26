//! In-Core WASM plugin runtime (docs/10 §6.5).
//!
//! Wasmtime is embedded **only in Core** (never in GUI/CLI). Each `kind: wasm`
//! plugin is a single `.wasm` module compiled once into a cached `Module` and
//! executed in a fresh isolated `Store` per action invocation:
//!
//! - linear memory is hard-capped by `runtime.max_memory_bytes` via
//!   [`ResourceLimiter`];
//! - Wasmtime fuel is set from `runtime.max_fuel` and the wall-clock call is
//!   bounded by `runtime.timeout_ms` (fuel exhaustion maps to `plugin_timeout`);
//! - traps / panics / OOM / bad ABI responses are caught and mapped to stable
//!   error codes; the plugin is marked failed with a short diagnostic and Core
//!   and terminal sessions are never interrupted;
//! - the ABI is a zero-host-import JSON exchange over linear memory
//!   (`dotterm_alloc` / `dotterm_dealloc` / `dotterm_invoke`); no WASI
//!   filesystem, network, clock or secret capability is linked.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, Error as AnyError};
use dotterm_plugin::WasmRuntimeSpec;
use serde::Deserialize;
use serde_json::Value;
use wasmtime::{
    Config, Engine, Instance, Module, ResourceLimiter, Store, Trap, TypedFunc,
};

/// Max bytes of a serialized action request passed into the WASM module.
pub const MAX_REQUEST_BYTES: usize = 64 * 1024;
/// Max bytes of a serialized action response read from the WASM module.
pub const MAX_RESPONSE_BYTES: usize = 64 * 1024;
/// Max bytes of an error/trap message retained in a plugin status diagnostic.
const MAX_DIAGNOSTIC_BYTES: usize = 240;
/// Deterministic stack limit for plugins (bytes).
const MAX_WASM_STACK: usize = 512 * 1024;

/// Stable result of a WASM action invocation.
#[derive(Debug, Clone)]
pub struct WasmActionOutcome {
    pub ok: bool,
    pub message: Option<String>,
    pub data: Option<Value>,
}

/// Stable error code + short diagnostic for a WASM failure.
#[derive(Debug, Clone)]
pub struct WasmActionError {
    pub code: &'static str,
    pub message: String,
}

impl WasmActionError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        let mut message = message.into();
        if message.len() > MAX_DIAGNOSTIC_BYTES {
            message.truncate(MAX_DIAGNOSTIC_BYTES);
            message.push_str("...");
        }
        Self { code, message }
    }
}

#[derive(Deserialize)]
struct PluginResponse {
    ok: bool,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    data: Option<Value>,
}

struct MemoryLimits {
    max_memory_bytes: usize,
}

impl ResourceLimiter for MemoryLimits {
    fn memory_growing(
        &mut self,
        _current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> Result<bool, AnyError> {
        let cap = maximum.map(|m| m.min(self.max_memory_bytes)).unwrap_or(self.max_memory_bytes);
        if desired > cap {
            return Err(anyhow!("WASM memory limit exceeded ({desired} > {cap} bytes)"));
        }
        Ok(true)
    }

    fn table_growing(
        &mut self,
        _current: usize,
        desired: usize,
        maximum: Option<usize>,
    ) -> Result<bool, AnyError> {
        let cap = maximum.unwrap_or(1024);
        Ok(desired <= cap)
    }
}

/// Compiled module cache keyed by plugin id (with digest checked by the caller).
/// Cheap to clone: the engine and module cache are shared via `Arc`.
#[derive(Clone)]
pub struct WasmRuntime {
    engine: Arc<Engine>,
    modules: Arc<Mutex<HashMap<String, Arc<Module>>>>,
}

impl WasmRuntime {
    pub fn new() -> Self {
        let mut config = Config::new();
        config.consume_fuel(true);
        config.max_wasm_stack(MAX_WASM_STACK);
        config.wasm_backtrace_details(wasmtime::WasmBacktraceDetails::Disable);
        let engine = Engine::new(&config).expect("valid Wasmtime engine configuration");
        Self { engine: Arc::new(engine), modules: Arc::new(Mutex::new(HashMap::new())) }
    }

    /// Compile and cache a `.wasm` module. A compile failure is a diagnostic
    /// (`plugin_wasm_load_failed`), never a Core panic.
    pub fn load_module(
        &self,
        plugin_id: &str,
        bytes: &[u8],
    ) -> Result<Arc<Module>, WasmActionError> {
        Module::new(&self.engine, bytes)
            .map(Arc::new)
            .map_err(|e| {
                WasmActionError::new(
                    "plugin_wasm_load_failed",
                    format!("failed to compile WASM module: {}", short_error(&e)),
                )
            })
            .inspect(|module| {
                if let Ok(mut modules) = self.modules.lock() {
                    modules.insert(plugin_id.to_string(), module.clone());
                }
            })
    }

    pub fn unload(&self, plugin_id: &str) {
        if let Ok(mut modules) = self.modules.lock() {
            modules.remove(plugin_id);
        }
    }

    pub fn has_module(&self, plugin_id: &str) -> bool {
        self.modules
            .lock()
            .map(|modules| modules.contains_key(plugin_id))
            .unwrap_or(false)
    }

    pub fn loaded_ids(&self) -> Vec<String> {
        self.modules
            .lock()
            .map(|modules| modules.keys().cloned().collect())
            .unwrap_or_default()
    }

    /// Execute a declared action in an isolated store and return its outcome.
    pub async fn invoke(
        &self,
        plugin_id: &str,
        spec: &WasmRuntimeSpec,
        action_id: &str,
        session_id: Option<&str>,
        args: &std::collections::BTreeMap<String, String>,
        payload: Option<&Value>,
    ) -> Result<WasmActionOutcome, WasmActionError> {
        let Some(module) = self
            .modules
            .lock()
            .ok()
            .and_then(|modules| modules.get(plugin_id).cloned())
        else {
            return Err(WasmActionError::new(
                "plugin_wasm_load_failed",
                "WASM module is not loaded",
            ));
        };
        let request = serde_json::json!({
            "action_id": action_id,
            "session_id": session_id,
            "args": args,
            "payload": payload,
        });
        let req_bytes = serde_json::to_vec(&request).map_err(|e| {
            WasmActionError::new("plugin_action_failed", format!("encode request: {e}"))
        })?;
        if req_bytes.len() > MAX_REQUEST_BYTES {
            return Err(WasmActionError::new(
                "plugin_action_failed",
                "action request exceeds 64 KiB limit",
            ));
        }
        let timeout = Duration::from_millis(spec.timeout_ms);
        let engine = (*self.engine).clone();
        let max_fuel = spec.max_fuel;
        let max_memory_bytes = spec.max_memory_bytes as usize;
        let join = tokio::task::spawn_blocking(move || {
            invoke_blocking(
                &engine,
                &module,
                &req_bytes,
                max_fuel,
                max_memory_bytes,
            )
        });
        match tokio::time::timeout(timeout, join).await {
            Err(_) => Err(WasmActionError::new(
                "plugin_timeout",
                format!("WASM action '{action_id}' exceeded {} ms", spec.timeout_ms),
            )),
            Ok(Err(join_err)) => Err(WasmActionError::new(
                "plugin_wasm_trap",
                format!("WASM invocation task failed: {join_err}"),
            )),
            Ok(Ok(result)) => result,
        }
    }
}

fn invoke_blocking(
    engine: &Engine,
    module: &Module,
    req_bytes: &[u8],
    max_fuel: u64,
    max_memory_bytes: usize,
) -> Result<WasmActionOutcome, WasmActionError> {
    let mut store = Store::new(engine, MemoryLimits { max_memory_bytes });
    store.limiter(|limits| limits);
    store.set_fuel(max_fuel).map_err(|e| {
        WasmActionError::new("plugin_wasm_load_failed", format!("set fuel: {}", short_error(&e)))
    })?;
    let instance = Instance::new(&mut store, module, &[]).map_err(|e| {
        classify_wasm_error("instantiate", &e)
    })?;
    let memory = instance.get_memory(&mut store, "memory").ok_or_else(|| {
        WasmActionError::new("plugin_wasm_load_failed", "WASM module does not export 'memory'")
    })?;
    let alloc = typed::<i32, i32>(&mut store, &instance, "dotterm_alloc")?;
    let dealloc = typed::<(i32, i32), ()>(&mut store, &instance, "dotterm_dealloc")?;
    let invoke = typed::<(i32, i32), i64>(&mut store, &instance, "dotterm_invoke")?;

    let req_ptr = match alloc.call(&mut store, req_bytes.len() as i32) {
        Ok(ptr) if ptr > 0 => ptr,
        Ok(_) => return Err(WasmActionError::new("plugin_action_failed", "WASM alloc failed")),
        Err(e) => return Err(classify_wasm_error("alloc", &e)),
    };
    let write_result = memory.write(&mut store, req_ptr as usize, req_bytes);
    if let Err(e) = write_result {
        let _ = dealloc.call(&mut store, (req_ptr, req_bytes.len() as i32));
        return Err(WasmActionError::new(
            "plugin_wasm_trap",
            format!("write request to WASM memory: {e}"),
        ));
    }
    let packed = invoke
        .call(&mut store, (req_ptr, req_bytes.len() as i32))
        .map_err(|e| classify_wasm_error("invoke", &e))?;
    let _ = dealloc.call(&mut store, (req_ptr, req_bytes.len() as i32));

    let out_ptr = (packed as u32) as usize;
    let out_len = ((packed as u64 >> 32) as u32) as usize;
    if out_ptr == 0 || out_len == 0 || out_len > MAX_RESPONSE_BYTES {
        return Err(WasmActionError::new(
            "plugin_wasm_trap",
            "WASM plugin returned an invalid or oversized response buffer",
        ));
    }
    let mut out = vec![0u8; out_len];
    if let Err(e) = memory.read(&store, out_ptr, &mut out) {
        return Err(WasmActionError::new(
            "plugin_wasm_trap",
            format!("read response from WASM memory: {e}"),
        ));
    }
    let _ = dealloc.call(&mut store, (out_ptr as i32, out_len as i32));
    let response: PluginResponse = serde_json::from_slice(&out).map_err(|e| {
        WasmActionError::new("plugin_wasm_trap", format!("invalid WASM response JSON: {e}"))
    })?;
    let message = response.message.map(|m| truncate(&m, MAX_DIAGNOSTIC_BYTES));
    Ok(WasmActionOutcome { ok: response.ok, message, data: response.data })
}

fn typed<I, O>(
    store: &mut Store<MemoryLimits>,
    instance: &Instance,
    name: &str,
) -> Result<TypedFunc<I, O>, WasmActionError>
where
    I: wasmtime::WasmParams,
    O: wasmtime::WasmResults,
{
    instance
        .get_typed_func::<I, O>(&mut *store, name)
        .map_err(|e| {
            WasmActionError::new(
                "plugin_wasm_load_failed",
                format!("WASM export '{name}' missing or wrong signature: {}", short_error(&e)),
            )
        })
}

fn classify_wasm_error(phase: &str, err: &AnyError) -> WasmActionError {
    let text = short_error(err);
    if let Some(trap) = err.downcast_ref::<Trap>() {
        if matches!(trap, Trap::OutOfFuel) {
            return WasmActionError::new("plugin_timeout", "WASM action ran out of fuel");
        }
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("out of fuel") || lower.contains("all fuel consumed") {
        return WasmActionError::new("plugin_timeout", "WASM action ran out of fuel");
    }
    if lower.contains("memory limit") || lower.contains("out of memory") {
        return WasmActionError::new("plugin_wasm_limit", text);
    }
    WasmActionError::new("plugin_wasm_trap", format!("WASM {phase} trap: {text}"))
}

fn short_error(err: &AnyError) -> String {
    truncate(&err.to_string(), MAX_DIAGNOSTIC_BYTES)
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    text.chars().take(max).collect::<String>() + "..."
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal WASM module exporting `memory` (1 page) plus ABI functions.
    /// `dotterm_invoke` immediately executes `unreachable` (trap).
    fn trap_module_bytes() -> Vec<u8> {
        // Minimal core WASM module: 1 memory page, dotterm_alloc -> 1024,
        // dotterm_dealloc -> nop, dotterm_invoke -> unreachable (trap).
        vec![
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x01, 0x11, 0x03, 0x60,
            0x01, 0x7f, 0x01, 0x7f, 0x60, 0x02, 0x7f, 0x7f, 0x00, 0x60, 0x02, 0x7f,
            0x7f, 0x01, 0x7e, 0x03, 0x04, 0x03, 0x00, 0x01, 0x02, 0x05, 0x03, 0x01,
            0x00, 0x01, 0x07, 0x3d, 0x04, 0x06, 0x6d, 0x65, 0x6d, 0x6f, 0x72, 0x79,
            0x02, 0x00, 0x0d, 0x64, 0x6f, 0x74, 0x74, 0x65, 0x72, 0x6d, 0x5f, 0x61,
            0x6c, 0x6c, 0x6f, 0x63, 0x00, 0x00, 0x0f, 0x64, 0x6f, 0x74, 0x74, 0x65,
            0x72, 0x6d, 0x5f, 0x64, 0x65, 0x61, 0x6c, 0x6c, 0x6f, 0x63, 0x00, 0x01,
            0x0e, 0x64, 0x6f, 0x74, 0x74, 0x65, 0x72, 0x6d, 0x5f, 0x69, 0x6e, 0x76,
            0x6f, 0x6b, 0x65, 0x00, 0x02, 0x0a, 0x0e, 0x03, 0x05, 0x00, 0x41, 0x80,
            0x08, 0x0b, 0x02, 0x00, 0x0b, 0x03, 0x00, 0x00, 0x0b,
        ]
    }

    #[tokio::test]
    async fn trap_is_isolated_and_reported_as_plugin_wasm_trap() {
        let mut runtime = WasmRuntime::new();
        runtime.load_module("com.example.trap", &trap_module_bytes()).unwrap();
        let spec = WasmRuntimeSpec::default();
        let err = runtime
            .invoke("com.example.trap", &spec, "greet", None, &Default::default(), None)
            .await
            .unwrap_err();
        assert_eq!(err.code, "plugin_wasm_trap");
        assert!(runtime.has_module("com.example.trap"));
    }

    #[tokio::test]
    async fn invalid_module_is_reported_not_panicking() {
        let mut runtime = WasmRuntime::new();
        let err = runtime.load_module("com.example.bad", b"not a wasm module").unwrap_err();
        assert_eq!(err.code, "plugin_wasm_load_failed");
        assert!(!runtime.has_module("com.example.bad"));
    }
}
