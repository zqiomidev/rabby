//! Reusable runtime loop for external plugin processes (stdio JSON lines).
//!
//! The Core Plugin Host speaks line-delimited JSON on stdin/stdout:
//!
//! ```text
//! host -> plugin: {"type":"hello","plugin_id":...,"manifest_digest":...,"api_version":"1","protocol_version":1,"socket":"..."}
//! plugin -> host: {"type":"ready","plugin_id":"<id>"}
//! host -> plugin: {"type":"action","request_id":...,"plugin_id":...,"action_id":...,"session_id":...,"args":{...}}
//! plugin -> host: {"type":"action_result","request_id":...,"ok":true,"message":"...","data":{...}}
//! ```
//!
//! [`serve`] / [`run_stdio`] implement this loop (including additive `data`
//! results). [`RuntimeHello::connect_client`] builds a [`PluginClient`] for
//! the Core socket announced in `hello`, so plugin actions can call allowed
//! Core operations with the fixed `source=plugin` audit identity.

use std::collections::BTreeMap;
use std::future::Future;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt, BufReader};

use crate::client::ClientOptions;
use crate::error::{ErrorCode, SdkError};
use crate::plugin::{PluginClient, PluginIdentity};

/// Host `hello` message sent before any actions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeHello {
    pub plugin_id: String,
    #[serde(default)]
    pub manifest_digest: String,
    #[serde(default)]
    pub api_version: String,
    #[serde(default)]
    pub protocol_version: u32,
    /// Core IPC socket/pipe name announced by the host (optional).
    #[serde(default)]
    pub socket: Option<String>,
}

impl RuntimeHello {
    /// Apply the host-announced socket to `options` and connect as this plugin
    /// identity (`PluginClient`, fixed `source=plugin`).
    pub fn client_options(&self, mut options: ClientOptions) -> ClientOptions {
        if let Some(socket) = self
            .socket
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            options = options.socket(socket);
        }
        options
    }

    /// Connect a [`PluginClient`] bound to this plugin identity using the
    /// host-announced socket (or the base options socket when absent).
    pub async fn connect_client(&self, options: ClientOptions) -> Result<PluginClient, SdkError> {
        if self.plugin_id.trim().is_empty() {
            return Err(SdkError::invalid_argument("hello.plugin_id must not be empty"));
        }
        let mut identity =
            PluginIdentity::new(self.plugin_id.clone(), self.manifest_digest.clone());
        if !self.api_version.trim().is_empty() {
            identity = identity.api_version(self.api_version.clone());
        }
        PluginClient::connect(self.client_options(options), identity).await
    }
}

/// Host `action` message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeAction {
    pub request_id: String,
    #[serde(default)]
    pub plugin_id: String,
    pub action_id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub args: BTreeMap<String, String>,
}

/// Plugin reply to one action (`action_result`). `data` is additive.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionReply {
    pub ok: bool,
    pub message: Option<String>,
    pub data: Option<serde_json::Value>,
}

impl ActionReply {
    pub fn ok() -> Self {
        Self {
            ok: true,
            message: None,
            data: None,
        }
    }

    pub fn ok_with_message(message: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: Some(message.into()),
            data: None,
        }
    }

    pub fn ok_with_data(data: serde_json::Value) -> Self {
        Self {
            ok: true,
            message: None,
            data: Some(data),
        }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: Some(message.into()),
            data: None,
        }
    }
}

/// Serve the plugin stdio protocol on arbitrary async streams.
///
/// The handler receives each `action` together with the most recent `hello`
/// (so it can lazily connect a [`PluginClient`]). Malformed/unknown lines are
/// ignored; EOF ends the loop cleanly.
pub async fn serve<R, W, F, Fut>(
    reader: R,
    mut writer: W,
    mut handler: F,
) -> Result<(), SdkError>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
    F: FnMut(RuntimeAction, RuntimeHello) -> Fut,
    Fut: Future<Output = ActionReply>,
{
    let mut reader = reader;
    let mut hello: Option<RuntimeHello> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .await
            .map_err(|e| SdkError::new(ErrorCode::IpcError, format!("stdin read failed: {e}")))?;
        if n == 0 {
            return Ok(());
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            continue; // tolerate stray output
        };
        match value.get("type").and_then(|v| v.as_str()) {
            Some("hello") => {
                let parsed: RuntimeHello = match serde_json::from_value(value) {
                    Ok(h) => h,
                    Err(_) => continue,
                };
                if let Ok(expected) = std::env::var(rabby_brand::ENV_PLUGIN_ID) {
                    let expected = expected.trim();
                    if !expected.is_empty() && expected != parsed.plugin_id {
                        return Err(SdkError::new(
                            ErrorCode::InvalidArgument,
                            format!(
                                "host hello plugin_id '{}' does not match {} '{}'",
                                parsed.plugin_id,
                                rabby_brand::ENV_PLUGIN_ID,
                                expected
                            ),
                        ));
                    }
                }
                write_json_line(
                    &mut writer,
                    &serde_json::json!({"type": "ready", "plugin_id": parsed.plugin_id}),
                )
                .await?;
                hello = Some(parsed);
            }
            Some("action") => {
                let action: RuntimeAction = match serde_json::from_value(value) {
                    Ok(a) => a,
                    Err(_) => continue,
                };
                let reply = handler(action.clone(), hello.clone().unwrap_or_default()).await;
                let mut payload = serde_json::json!({
                    "type": "action_result",
                    "request_id": action.request_id,
                    "ok": reply.ok,
                });
                if let Some(message) = &reply.message {
                    payload["message"] = serde_json::Value::String(message.clone());
                }
                if let Some(data) = &reply.data {
                    payload["data"] = data.clone();
                }
                write_json_line(&mut writer, &payload).await?;
            }
            _ => continue,
        }
    }
}

/// Run the plugin stdio protocol on the process stdin/stdout.
pub async fn run_stdio<F, Fut>(handler: F) -> Result<(), SdkError>
where
    F: FnMut(RuntimeAction, RuntimeHello) -> Fut,
    Fut: Future<Output = ActionReply>,
{
    let reader = BufReader::new(tokio::io::stdin());
    let writer = tokio::io::stdout();
    serve(reader, writer, handler).await
}

async fn write_json_line<W: AsyncWrite + Unpin>(
    writer: &mut W,
    value: &serde_json::Value,
) -> Result<(), SdkError> {
    let mut bytes = serde_json::to_vec(value)
        .map_err(|e| SdkError::new(ErrorCode::InternalError, format!("serialize error: {e}")))?;
    bytes.push(b'\n');
    writer
        .write_all(&bytes)
        .await
        .map_err(|e| SdkError::new(ErrorCode::IpcError, format!("stdout write failed: {e}")))?;
    writer
        .flush()
        .await
        .map_err(|e| SdkError::new(ErrorCode::IpcError, format!("stdout flush failed: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{duplex, AsyncBufReadExt, BufReader};

    #[tokio::test]
    async fn stdio_loop_emits_ready_and_action_results_with_data() {
        let (client_io, server_io) = duplex(16 * 1024);
        let (server_read, server_write) = tokio::io::split(server_io);
        let reader = BufReader::new(server_read);
        let server = tokio::spawn(async move {
            serve(reader, server_write, |action, hello| async move {
                match action.action_id.as_str() {
                    "greet" => ActionReply::ok_with_message(format!(
                        "hello {} from {}",
                        action.args.get("name").cloned().unwrap_or_default(),
                        hello.plugin_id
                    )),
                    "state" => ActionReply::ok_with_data(serde_json::json!({"visible": true})),
                    _ => ActionReply::failed("unknown action"),
                }
            })
            .await
        });
        let (client_read, mut client_write) = tokio::io::split(client_io);
        let mut lines = BufReader::new(client_read).lines();

        client_write
            .write_all(
                b"{\"type\":\"hello\",\"plugin_id\":\"com.example.demo\",\"manifest_digest\":\"d\",\"api_version\":\"1\",\"protocol_version\":1,\"socket\":\"sock\"}\n",
            )
            .await
            .unwrap();
        client_write.flush().await.unwrap();
        let ready: serde_json::Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(ready["type"], "ready");
        assert_eq!(ready["plugin_id"], "com.example.demo");

        // Malformed lines are tolerated.
        client_write.write_all(b"not json\n{\"type\":\"action\",\"request_id\":\"r1\",\"plugin_id\":\"com.example.demo\",\"action_id\":\"state\"}\n").await.unwrap();
        client_write
            .write_all(
                b"{\"type\":\"action\",\"request_id\":\"r2\",\"plugin_id\":\"com.example.demo\",\"action_id\":\"greet\",\"args\":{\"name\":\"world\"}}\n",
            )
            .await
            .unwrap();
        client_write
            .write_all(
                b"{\"type\":\"action\",\"request_id\":\"r3\",\"plugin_id\":\"com.example.demo\",\"action_id\":\"bad\"}\n",
            )
            .await
            .unwrap();
        client_write.flush().await.unwrap();

        let first: serde_json::Value =
            serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(first["type"], "action_result");
        assert_eq!(first["request_id"], "r1");
        assert_eq!(first["ok"], true);
        assert_eq!(first["data"]["visible"], true);

        let second: serde_json::Value =
            serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(second["request_id"], "r2");
        assert_eq!(second["message"], "hello world from com.example.demo");

        let third: serde_json::Value =
            serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(third["request_id"], "r3");
        assert_eq!(third["ok"], false);
        assert_eq!(third["message"], "unknown action");

        drop(lines);
        drop(client_write);
        server.await.unwrap().unwrap();
    }

    #[test]
    fn hello_applies_host_socket_to_client_options() {
        let hello = RuntimeHello {
            plugin_id: "com.example.demo".into(),
            manifest_digest: "d".into(),
            api_version: "1".into(),
            protocol_version: 1,
            socket: Some("host-socket".into()),
        };
        let opts = hello.client_options(ClientOptions::default().socket("base-socket"));
        assert_eq!(opts.socket.as_deref(), Some("host-socket"));
        let hello_no_socket = RuntimeHello {
            socket: None,
            ..hello
        };
        let opts = hello_no_socket.client_options(ClientOptions::default().socket("base-socket"));
        assert_eq!(opts.socket.as_deref(), Some("base-socket"));
    }
}
