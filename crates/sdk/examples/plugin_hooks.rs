//! Plugin-side SDK example: bind a plugin identity, observe Hooks, read a
//! session and invoke plugin management APIs (docs/10 §6.4, §7).
//!
//! Usage (the plugin must be discovered by Core, enabled and granted
//! `session.list`, `session.read`, `hooks.subscribe` in `global.yaml`):
//!
//! ```bash
//! cargo run -p dotterm-sdk --example plugin_hooks -- \
//!   <plugin-id> <manifest-sha256> <profile-id>
//! ```
//!
//! The example uses the fixed `plugin` source for `PluginClient` and a regular
//! `sdk` client to open/close a background session so a real `session.opened`
//! and `session.closed` Hook pair is delivered and printed.

use std::time::Duration;

use dotterm_sdk::{
    Client, ClientOptions, ErrorCode, HookFilter, PluginActionOptions, PluginClient, PluginIdentity,
    SdkError, SessionCloseOptions, SessionOpenOptions, SessionReadOptions,
};

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

fn hook_timeout() -> SdkError {
    SdkError::new(
        ErrorCode::Other("hook_timeout".into()),
        "timed out waiting for a hook event",
    )
}

async fn next_hook(plugin: &mut PluginClient) -> Result<dotterm_sdk::HookEvent, SdkError> {
    tokio::time::timeout(Duration::from_secs(15), plugin.next_hook_event())
        .await
        .map_err(|_| hook_timeout())?
}

async fn run() -> Result<(), SdkError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (Some(plugin_id), Some(manifest_digest), Some(profile_id)) =
        (args.first(), args.get(1), args.get(2))
    else {
        return Err(SdkError::new(
            ErrorCode::InvalidArgument,
            "usage: plugin_hooks <plugin-id> <manifest-digest> <profile-id>",
        ));
    };

    let options = ClientOptions::default();
    let client = Client::connect(options.clone()).await?;
    let identity = PluginIdentity::new(plugin_id.clone(), manifest_digest.clone());
    let mut plugin = PluginClient::connect(options, identity).await?;
    println!(
        "plugin: id={} source={} operations={} events={}",
        plugin.plugin_id(),
        plugin.source(),
        plugin.granted_operations().join(","),
        plugin.granted_events().join(",")
    );

    // Management APIs on the regular SDK client (source = sdk).
    let plugins = client.plugins().list().await?;
    println!("plugins: count={}", plugins.plugins.len());
    let status = client.plugins().status(plugin_id).await?;
    println!(
        "plugin status: enabled={} valid={} state={:?}",
        status.enabled, status.valid, status.state
    );
    let action = client
        .plugins()
        .action_with(plugin_id, "greet", PluginActionOptions::default())
        .await;
    match action {
        Ok(result) => println!(
            "plugin action: ok={} elapsed_ms={}",
            result.ok, result.elapsed_ms
        ),
        Err(error) => println!("plugin action skipped: {}", error.code_str()),
    }

    let subscribed = plugin
        .hooks_subscribe(HookFilter::new().events(["session.opened", "session.closed"]))
        .await?;
    println!("hooks subscribed: {}", subscribed.events.join(","));

    // Trigger a real session lifecycle through the regular SDK client.
    let session = client
        .sessions()
        .open(profile_id, SessionOpenOptions::default().background(true))
        .await?;
    println!("trigger opened: session={}", session.session_id);

    let opened = next_hook(&mut plugin).await?;
    println!(
        "hook: name={} session={}",
        opened.name,
        opened
            .session_id
            .as_ref()
            .map(|id| id.as_str())
            .unwrap_or("-")
    );

    let sessions = plugin.session_list().await?;
    println!("plugin session list: sessions={}", sessions.sessions.len());
    let read = plugin
        .session_read(
            &session.session_id,
            SessionReadOptions::new().max_lines(10).max_bytes(2048),
        )
        .await?;
    println!(
        "plugin read: lines={} bytes={} truncated={}",
        read.line_count, read.byte_len, read.truncated
    );

    client
        .sessions()
        .close(&session.session_id, SessionCloseOptions::default())
        .await?;
    println!("trigger closed: session={}", session.session_id);

    let closed = next_hook(&mut plugin).await?;
    println!(
        "hook: name={} session={}",
        closed.name,
        closed
            .session_id
            .as_ref()
            .map(|id| id.as_str())
            .unwrap_or("-")
    );
    if let Some(dropped) = closed.dropped() {
        println!(
            "hook dropped: name={} count={} last_seq={}",
            dropped.name, dropped.dropped_count, dropped.last_seq
        );
    }

    plugin.hooks_unsubscribe().await?;
    println!("hooks unsubscribed");
    Ok(())
}
