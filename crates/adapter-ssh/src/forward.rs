//! SSH port forwarding helpers (docs/07 §6.5).
//!
//! - Local (`-L`): binds a local TCP listener, each accepted connection opens
//!   an SSH `direct-tcpip` channel to `destination`.
//! - Dynamic (`-D`): local SOCKS5 (RFC 1928, CONNECT only, no auth) server over
//!   the same `direct-tcpip` mechanism.
//! - Remote (`-R`): handled by [`crate::ClientHandler`] receiving
//!   `forwarded-tcpip` channels; the bind→destination mapping lives in
//!   [`RemoteForwardMap`].
//!
//! All listener tasks are tracked by the adapter and aborted on `close()` or
//! drop; their child connection tasks live in a `JoinSet` that aborts them
//! when the listener task itself is aborted (no leaked tasks/sockets).

use std::{
    collections::HashMap,
    net::{Ipv4Addr, Ipv6Addr, SocketAddr},
    sync::{Arc, Mutex, RwLock},
    time::Duration,
};

use russh::{
    client::{Handle, Msg},
    Channel,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::{JoinHandle, JoinSet},
};

use crate::{config::PortForwardSpec, ClientHandler};

/// Mapping from server-side forwarded bind `(address, port)` to the local
/// destination `(host, port)` that incoming `forwarded-tcpip` channels reach.
pub(crate) type RemoteForwardMap = Arc<Mutex<HashMap<(String, u32), (String, u16)>>>;

/// The session handle currently backing local/dynamic forwards. Shared with
/// listener tasks so a transport reconnect swaps the session without
/// rebinding local listeners.
pub(crate) type SharedSession = Arc<RwLock<Option<Arc<Handle<ClientHandler>>>>>;

pub(crate) fn remote_forward_map(remote: &[PortForwardSpec]) -> RemoteForwardMap {
    let mut map = HashMap::new();
    for fwd in remote {
        map.insert(
            (fwd.bind_host.clone(), u32::from(fwd.bind_port)),
            (fwd.destination_host.clone(), fwd.destination_port),
        );
    }
    Arc::new(Mutex::new(map))
}

pub(crate) fn new_shared_session() -> SharedSession {
    Arc::new(RwLock::new(None))
}

fn current_session(shared: &SharedSession) -> Option<Arc<Handle<ClientHandler>>> {
    shared
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
}

async fn pipe_tcp_channel(mut tcp: TcpStream, channel: Channel<Msg>) {
    let mut stream = channel.into_stream();
    let _ = tokio::io::copy_bidirectional(&mut tcp, &mut stream).await;
}

/// Spawn the accept loop for a local (`-L`) forward whose listener is
/// already bound (so bind errors are reported synchronously by `connect`).
pub(crate) fn spawn_local_forward(
    listener: TcpListener,
    spec: PortForwardSpec,
    shared: SharedSession,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let bind_label = format!("{}:{}", spec.bind_host, spec.bind_port);
        let mut connections: JoinSet<()> = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    match accepted {
                        Ok((tcp, peer)) => {
                            let Some(session) = current_session(&shared) else {
                                drop(tcp);
                                continue;
                            };
                            let dest_host = spec.destination_host.clone();
                            let dest_port = u32::from(spec.destination_port);
                            let bind_label = bind_label.clone();
                            connections.spawn(async move {
                                let channel = session
                                    .channel_open_direct_tcpip(
                                        dest_host,
                                        dest_port,
                                        peer.ip().to_string(),
                                        u32::from(peer.port()),
                                    )
                                    .await;
                                match channel {
                                    Ok(channel) => pipe_tcp_channel(tcp, channel).await,
                                    Err(e) => {
                                        tracing::warn!(
                                            bind = %bind_label,
                                            error = %e,
                                            "local port forward: direct-tcpip channel failed"
                                        );
                                    }
                                }
                            });
                        }
                        Err(e) => {
                            tracing::warn!(bind = %bind_label, error = %e, "local port forward accept failed");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                    }
                }
                res = connections.join_next(), if !connections.is_empty() => {
                    if let Some(Err(e)) = res {
                        if e.is_panic() {
                            tracing::warn!(bind = %bind_label, "local port forward connection task panicked");
                        }
                    }
                }
            }
        }
    })
}

/// Spawn the accept loop for a dynamic (`-D`) SOCKS5 forward.
pub(crate) fn spawn_dynamic_forward(
    listener: TcpListener,
    shared: SharedSession,
) -> JoinHandle<()> {
    tokio::spawn(async move {
        let bind_label = listener
            .local_addr()
            .map(|a| a.to_string())
            .unwrap_or_else(|_| "?".into());
        let mut connections: JoinSet<()> = JoinSet::new();
        loop {
            tokio::select! {
                accepted = listener.accept() => {
                    match accepted {
                        Ok((tcp, _peer)) => {
                            let Some(session) = current_session(&shared) else {
                                drop(tcp);
                                continue;
                            };
                            connections.spawn(async move {
                                if let Err(e) = serve_socks5(tcp, session).await {
                                    tracing::debug!(error = %e, "SOCKS5 connection ended with error");
                                }
                            });
                        }
                        Err(e) => {
                            tracing::warn!(bind = %bind_label, error = %e, "dynamic port forward accept failed");
                            tokio::time::sleep(Duration::from_millis(50)).await;
                        }
                    }
                }
                res = connections.join_next(), if !connections.is_empty() => {
                    if let Some(Err(e)) = res {
                        if e.is_panic() {
                            tracing::warn!(bind = %bind_label, "SOCKS5 connection task panicked");
                        }
                    }
                }
            }
        }
    })
}

/// Minimal SOCKS5 server: CONNECT command only, no authentication.
async fn serve_socks5(mut tcp: TcpStream, session: Arc<Handle<ClientHandler>>) -> std::io::Result<()> {
    // Greeting: VER, NMETHODS, METHODS...
    let mut head = [0u8; 2];
    tcp.read_exact(&mut head).await?;
    if head[0] != 0x05 {
        return Ok(());
    }
    let mut methods = vec![0u8; head[1] as usize];
    tcp.read_exact(&mut methods).await?;
    if !methods.contains(&0x00) {
        let _ = tcp.write_all(&[0x05, 0xff]).await;
        return Ok(());
    }
    tcp.write_all(&[0x05, 0x00]).await?;

    // Request: VER, CMD, RSV, ATYP, DST.ADDR, DST.PORT
    let mut req = [0u8; 4];
    tcp.read_exact(&mut req).await?;
    if req[0] != 0x05 {
        let _ = tcp.write_all(&[0x05, 0x01, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
        return Ok(());
    }
    let host = match req[3] {
        0x01 => {
            let mut octets = [0u8; 4];
            tcp.read_exact(&mut octets).await?;
            Ipv4Addr::from(octets).to_string()
        }
        0x03 => {
            let mut len = [0u8; 1];
            tcp.read_exact(&mut len).await?;
            let mut domain = vec![0u8; len[0] as usize];
            tcp.read_exact(&mut domain).await?;
            match String::from_utf8(domain) {
                Ok(domain) if !domain.is_empty() => domain,
                _ => {
                    let _ = tcp.write_all(&[0x05, 0x01, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
                    return Ok(());
                }
            }
        }
        0x04 => {
            let mut octets = [0u8; 16];
            tcp.read_exact(&mut octets).await?;
            Ipv6Addr::from(octets).to_string()
        }
        _ => {
            let _ = tcp.write_all(&[0x05, 0x08, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
            return Ok(());
        }
    };
    let mut port_bytes = [0u8; 2];
    tcp.read_exact(&mut port_bytes).await?;
    let port = u16::from_be_bytes(port_bytes);

    if req[1] != 0x01 {
        // Only CONNECT is supported (no BIND / UDP ASSOCIATE).
        let _ = tcp.write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
        return Ok(());
    }

    let (orig_host, orig_port) = tcp
        .local_addr()
        .map(|a: SocketAddr| (a.ip().to_string(), u32::from(a.port())))
        .unwrap_or_else(|_| ("127.0.0.1".to_string(), 0));
    match session
        .channel_open_direct_tcpip(host, u32::from(port), orig_host, orig_port)
        .await
    {
        Ok(channel) => {
            tcp.write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await?;
            pipe_tcp_channel(tcp, channel).await;
        }
        Err(_) => {
            let _ = tcp.write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
        }
    }
    Ok(())
}
