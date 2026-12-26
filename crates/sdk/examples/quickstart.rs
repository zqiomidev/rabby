//! Minimal external program using `dotterm-sdk` (docs/10 §9 Phase 1).
//!
//! Run against a running Core:
//!
//! ```bash
//! cargo run -p dotterm-sdk --example quickstart
//! cargo run -p dotterm-sdk --example quickstart -- <profile-id>
//! ```
//!
//! Uses `DOTTERM_SOCKET` when set, otherwise the per-user default socket. The
//! SDK never launches Core by default; unreachable Core returns `core_unavailable`.

use dotterm_sdk::{
    Client, ClientOptions, SdkError, SessionCloseOptions, SessionHistoryOptions, SessionOpenOptions,
    SessionReadOptions, SessionWaitOptions,
};

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        // Display prints `<stable_code>: <message>` and never includes secrets.
        eprintln!("error: {error}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), SdkError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let client = Client::connect(ClientOptions::default()).await?;

    println!(
        "connected: core={} protocol={} source={} negotiated={}",
        client.handshake().core_version,
        client.handshake().protocol_version,
        client.source(),
        client.handshake().negotiated
    );

    let hello = client.system().hello().await?;
    println!(
        "system hello: protocol={} capabilities={}",
        hello.protocol_version,
        hello.capabilities.len()
    );
    let status = client.system().status().await?;
    println!(
        "status: version={} uptime={}s sessions={} capabilities={}",
        status.version,
        status.uptime_seconds,
        status.session_count,
        status.capabilities.len()
    );
    let metrics = client.system().metrics().await?;
    println!(
        "metrics: frames_sent={} hook_subscriptions={}",
        metrics.frames_sent, metrics.hook_subscriptions
    );

    let profiles = client.profiles().list().await?;
    println!("profiles: {}", profiles.profiles.len());
    for profile in &profiles.profiles {
        println!("  - {} ({})", profile.id, profile.name);
    }
    let plugins = client.plugins().list().await?;
    println!("plugins: {}", plugins.plugins.len());

    let Some(profile_id) = args.first() else {
        println!("pass a profile id to open a session and send a command");
        return Ok(());
    };

    let diagnostics = client.profiles().validate(profile_id).await?;
    println!("profile diagnostics: {}", diagnostics.diagnostics.len());
    let profile = client.profiles().read(profile_id).await?;
    println!(
        "profile read: id={} revision={} bytes={}",
        profile.id,
        profile.revision,
        profile.content.len()
    );

    // Non-focusing open: does not steal Core focus or GUI tabs.
    let session = client
        .sessions()
        .open(profile_id, SessionOpenOptions::default().background(true))
        .await?;
    println!(
        "opened session {} (profile {}, state {})",
        session.session_id,
        session.profile_id,
        session.state.as_str()
    );
    let logging = client.sessions().logging(&session.session_id).await?;
    println!("logging: recording={}", logging.recording);
    let focus = client.sessions().focus(None).await?;
    println!(
        "focus: session={}",
        focus
            .session_id
            .as_ref()
            .map(|id| id.as_str())
            .unwrap_or("-")
    );
    let resized = client.sessions().resize(&session.session_id, 80, 24).await?;
    println!("resize: resized={} cols={} rows={}", resized.resized, resized.cols, resized.rows);

    client
        .sessions()
        .input(&session.session_id, "echo DOTTERM_SDK_OK")
        .await?;
    match client
        .sessions()
        .wait_with(
            &session.session_id,
            "DOTTERM_SDK_OK",
            SessionWaitOptions::default().timeout_ms(5_000),
        )
        .await
    {
        Ok(matched) => println!("matched text at seq {}", matched.seq),
        Err(error) => eprintln!("wait failed: {error}"),
    }
    let snapshot = client.sessions().snapshot(&session.session_id).await?;
    println!("--- snapshot ---\n{}", snapshot.text);

    let stats = client.sessions().stats(&session.session_id).await?;
    println!(
        "stats: input_bytes={} output_bytes={}",
        stats.stats.input_bytes, stats.stats.output_bytes
    );
    let read = client
        .sessions()
        .read_with(
            &session.session_id,
            SessionReadOptions::new().max_lines(20).max_bytes(4096),
        )
        .await?;
    println!(
        "read: lines={} bytes={} truncated={}",
        read.line_count, read.byte_len, read.truncated
    );
    let history = client
        .sessions()
        .history_with(
            &session.session_id,
            SessionHistoryOptions::new().max_lines(50),
        )
        .await?;
    println!(
        "history: lines={} total={} truncated={}",
        history.lines.len(),
        history.total_lines,
        history.truncated
    );
    let slice = client
        .sessions()
        .snapshot_slice(&session.session_id, 0, 8)
        .await?;
    println!(
        "slice: start_row={} rows={} done={}",
        slice.start_row,
        slice.lines.len(),
        slice.done
    );

    client
        .sessions()
        .close(&session.session_id, SessionCloseOptions::default())
        .await?;
    println!("closed session {}", session.session_id);
    Ok(())
}
