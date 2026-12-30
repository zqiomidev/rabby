use super::*;

use rabby_profile::QuickCommandParam;


fn core_state(profiles: &[(&str, &str)]) -> (tempfile::TempDir, Arc<CoreState>) {
    let dir = tempfile::tempdir().unwrap();
    for (name, content) in profiles {
        std::fs::write(dir.path().join(name), content).unwrap();
    }
    let store = Arc::new(ProfileStore::with_dirs(vec![(
        dir.path().to_path_buf(),
        rabby_profile_store::ProfileScope::Extra,
    )]));
    let supervisor = Arc::new(SessionSupervisor::new());
    let (events, _) = broadcast::channel(256);
    let state = Arc::new(CoreState::new(store, supervisor, events));
    (dir, state)
}


async fn call(state: &Arc<CoreState>, request: Request) -> Response {
    let (tx, _rx) = mpsc::unbounded_channel();
    state.handle(1, request, &tx).await
}


fn core_state_with_runtime_state(
    profiles: &[(&str, &str)],
    state_dir: &std::path::Path,
) -> (tempfile::TempDir, Arc<CoreState>) {
    let dir = tempfile::tempdir().unwrap();
    for (name, content) in profiles {
        std::fs::write(dir.path().join(name), content).unwrap();
    }
    let store = Arc::new(ProfileStore::with_dirs(vec![(
        dir.path().to_path_buf(),
        rabby_profile_store::ProfileScope::Extra,
    )]));
    let supervisor = Arc::new(SessionSupervisor::new());
    let (events, _) = broadcast::channel(256);
    let state = Arc::new(
        CoreState::new(store, supervisor, events)
            .with_runtime_state(Arc::new(RuntimeStateStore::new(state_dir))),
    );
    (dir, state)
}


fn expect_error(response: Response) -> (String, String) {
    match response {
        Response::Error { code, message, .. } => (code, message),
        other => panic!("expected error response, got {other:?}"),
    }
}


fn ssh_profile_yaml(id: &str, port: u16, auth: &str, known_hosts_path: &str, policy: &str) -> String {
    format!(
        "schema_version: 1\nid: {id}\nkind: terminal\nconnection:\n  type: ssh\n  host: 127.0.0.1\n  port: {port}\n  username: dev\n  connect_timeout_seconds: 5\n  auth:\n{auth}  known_hosts:\n    policy: {policy}\n    path: '{known_hosts_path}'\n"
    )
}


fn line_delta_text(line: &rabby_protocol::LineDelta) -> String {
    line.runs.iter().map(|r| r.text.as_str()).collect::<String>().trim_end().to_string()
}


fn snapshot_text(snap: &rabby_protocol::TerminalSnapshot) -> String {
    snap.lines
        .iter()
        .map(|line| {
            line.runs
                .iter()
                .map(|run| run.text.as_str())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}


fn rss_mib() -> f64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{
            GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        counters.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = unsafe {
            GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb)
        };
        if ok != 0 {
            return counters.WorkingSetSize as f64 / (1024.0 * 1024.0);
        }
        0.0
    }
    #[cfg(not(windows))]
    {
        let statm = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
        let pages: f64 = statm
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0);
        pages * 4096.0 / (1024.0 * 1024.0)
    }
}


fn delta_text_all(delta: &rabby_protocol::TerminalDelta) -> String {
    delta
        .lines
        .iter()
        .map(|l| l.runs.iter().map(|r| r.text.as_str()).collect::<String>())
        .collect::<Vec<_>>()
        .join("\n")
}


fn qc() -> QuickCommand {
    QuickCommand {
        id: "deploy".into(),
        name: None,
        command: "./deploy.sh ${environment} ${tag}".into(),
        description: None,
        enabled: true,
        parameters: vec![
            QuickCommandParam {
                name: "environment".into(),
                description: None,
                required: true,
                choices: vec!["staging".into(), "production".into()],
                default: None,
            },
            QuickCommandParam {
                name: "tag".into(),
                description: None,
                required: false,
                choices: vec![],
                default: Some("latest".into()),
            },
        ],
        confirm: false,
        target: None,
        shortcut: None,
        raw: false,
        triggers: vec![],
    }
}


struct HistoryIo {
    chunks: std::collections::VecDeque<Vec<u8>>,
    status: rabby_session::TransportStatus,
}


#[async_trait::async_trait]
impl TerminalIo for HistoryIo {
    async fn read_bytes(&mut self) -> std::io::Result<Option<Vec<u8>>> {
        if let Some(chunk) = self.chunks.pop_front() {
            Ok(Some(chunk))
        } else {
            std::future::pending::<std::io::Result<Option<Vec<u8>>>>().await
        }
    }
    async fn write_bytes(&mut self, _data: &[u8]) -> std::io::Result<()> {
        Ok(())
    }
    async fn resize(
        &mut self,
        _cols: u16,
        _rows: u16,
        _pixel_width: u16,
        _pixel_height: u16,
    ) -> std::io::Result<()> {
        Ok(())
    }
    async fn close(&mut self) -> std::io::Result<()> {
        self.status = rabby_session::TransportStatus::Closed;
        Ok(())
    }
    fn status(&self) -> rabby_session::TransportStatus {
        self.status
    }
}


fn local_profile_yaml(id: &str, extra: &str) -> String {
    format!(
        "schema_version: 1\nid: {id}\nkind: terminal\nname: {id}\nconnection:\n  type: local\n  shell:\n    program: cmd.exe\n{extra}"
    )
}


async fn wait_snapshot_marker(
    state: &Arc<CoreState>,
    session_id: &str,
    marker: &str,
) {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        let snap = state.supervisor.snapshot(session_id).await.unwrap();
        if snapshot_text(&snap).contains(marker) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "marker {marker} never rendered"
        );
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
}

mod part1;
mod part2;
mod part3;
mod part4;
