//! Minimal external program using `dotterm-sdk` (docs/15 §9 Phase 1).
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
    Client, ClientOptions, SdkError, SessionCloseOptions, SessionOpenOptions, SessionWaitOptions,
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

    let status = client.system().status().await?;
    println!(
        "status: version={} uptime={}s sessions={} capabilities={}",
        status.version,
        status.uptime_seconds,
        status.session_count,
        status.capabilities.len()
    );

    let profiles = client.profiles().list().await?;
    println!("profiles: {}", profiles.profiles.len());
    for profile in &profiles.profiles {
        println!("  - {} ({})", profile.id, profile.name);
    }

    let Some(profile_id) = args.first() else {
        println!("pass a profile id to open a session and send a command");
        return Ok(());
    };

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

    client
        .sessions()
        .close(&session.session_id, SessionCloseOptions::default())
        .await?;
    println!("closed session {}", session.session_id);
    Ok(())
}
