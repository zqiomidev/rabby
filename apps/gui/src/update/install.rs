//! Classic Windows install hand-off for downloaded updates.
//!
//! Once the user confirms installation the GUI:
//! 1. re-verifies the downloaded artifact's SHA-256;
//! 2. spawns a detached PowerShell helper that waits for `rabby-gui.exe` and
//!    `rabby-daemon.exe` to exit, then runs the NSIS installer silently
//!    (`/S`) or replaces the portable layout (excluding `data/`), records the
//!    result in `<state>/update-result.json` and relaunches the GUI;
//! 3. asks Core to shut down gracefully (`system.shutdown`: flushes session
//!    state/scrollback, stops plugins/MCP HTTP and closes sessions) and quits.
//!
//! A failure before the GUI quits writes an abort flag the helper watches for,
//! so the helper exits without installing or launching a duplicate GUI.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rabby_protocol::{ClientSource, Request, Response, PROTOCOL_VERSION};

use super::release::ArtifactKind;

/// Where the running GUI lives and how it should be updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallLayout {
    pub gui_exe: PathBuf,
    pub install_root: PathBuf,
    /// True for a portable layout (`.portable` marker next to the exe).
    pub portable: bool,
    /// True for Cargo target/debug|release builds.
    pub dev_build: bool,
}

/// Detect the installation layout from the executable path.
pub fn detect_install_layout(exe: &Path) -> Option<InstallLayout> {
    let gui_exe = exe.to_path_buf();
    let install_root = rabby_paths::install_root_from(exe)?;
    let dev_build = rabby_paths::is_dev_binary(exe);
    let portable = !dev_build && install_root.join(rabby_paths::PORTABLE_MARKER).is_file();
    Some(InstallLayout {
        gui_exe,
        install_root,
        portable,
        dev_build,
    })
}

pub fn current_install_layout() -> Result<InstallLayout, String> {
    let exe = std::env::current_exe().map_err(|err| err.to_string())?;
    detect_install_layout(&exe).ok_or_else(|| "cannot resolve install root".to_string())
}

/// Preferred package kind for the running layout.
pub fn preferred_artifact_kind(layout: Option<&InstallLayout>) -> ArtifactKind {
    match layout {
        Some(layout) if layout.portable => ArtifactKind::PortableZip,
        _ => ArtifactKind::Installer,
    }
}

/// Inputs for the detached PowerShell update helper.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallHelperRequest {
    pub kind: ArtifactKind,
    pub artifact: PathBuf,
    pub version: String,
    pub layout: InstallLayout,
    pub result_file: PathBuf,
    pub log_file: PathBuf,
    pub script_dir: PathBuf,
    pub abort_file: PathBuf,
}

impl InstallHelperRequest {
    pub fn new(
        kind: ArtifactKind,
        artifact: PathBuf,
        version: String,
        layout: InstallLayout,
        state_dir: &Path,
    ) -> Self {
        let script_dir = super::state::updates_dir_in(state_dir);
        let unique = super::unique_id();
        let abort_file = script_dir.join(format!("update-abort-{unique}.flag"));
        Self {
            kind,
            artifact,
            version,
            layout,
            result_file: super::state::result_file_in(state_dir),
            log_file: state_dir.join("update-install.log"),
            script_dir,
            abort_file,
        }
    }
}

/// The helper script is pure ASCII so Windows PowerShell 5.1 parses it
/// regardless of the system code page.
pub const INSTALL_HELPER_PS1: &str = r#"param(
  [Parameter(Mandatory=$true)][string]$Mode,
  [Parameter(Mandatory=$true)][string]$Artifact,
  [string]$InstallRoot = "",
  [Parameter(Mandatory=$true)][string]$GuiExe,
  [Parameter(Mandatory=$true)][string]$ResultFile,
  [Parameter(Mandatory=$true)][string]$LogFile,
  [Parameter(Mandatory=$true)][string]$AbortFile,
  [string]$Version = ""
)
$ErrorActionPreference = 'Stop'
$utf8NoBom = [System.Text.UTF8Encoding]::new($false)
function Write-Log([string]$Message) {
  try {
    $dir = Split-Path -Parent $LogFile
    if ($dir -and -not (Test-Path -LiteralPath $dir)) {
      New-Item -ItemType Directory -Force -Path $dir | Out-Null
    }
    $line = ("{0} {1}`n" -f (Get-Date -Format o), $Message)
    [System.IO.File]::AppendAllText($LogFile, $line, $utf8NoBom)
  } catch {}
}
function Write-Result([string]$Status, [string]$Message) {
  try {
    $dir = Split-Path -Parent $ResultFile
    if ($dir -and -not (Test-Path -LiteralPath $dir)) {
      New-Item -ItemType Directory -Force -Path $dir | Out-Null
    }
    $obj = [ordered]@{
      status = $Status
      version = $Version
      message = $Message
      timestamp_ms = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    }
    $json = $obj | ConvertTo-Json -Compress
    [System.IO.File]::WriteAllText($ResultFile, $json, $utf8NoBom)
  } catch {}
}
function Restart-Gui([string]$ExePath) {
  if ($ExePath -and (Test-Path -LiteralPath $ExePath)) {
    Start-Process -FilePath $ExePath -WorkingDirectory (Split-Path -Parent $ExePath) | Out-Null
    Write-Log "restarted GUI: $ExePath"
    return $true
  }
  return $false
}
function Copy-Tree([string]$Source, [string]$Destination) {
  if (-not (Test-Path -LiteralPath $Destination)) {
    New-Item -ItemType Directory -Force -Path $Destination | Out-Null
  }
  Get-ChildItem -LiteralPath $Source -Force | ForEach-Object {
    $target = Join-Path $Destination $_.Name
    if ($_.PSIsContainer) {
      Copy-Tree $_.FullName $target
    } else {
      Copy-Item -LiteralPath $_.FullName -Destination $target -Force
    }
  }
}
$restartExe = $GuiExe
try {
  Write-Log "helper start mode=$Mode version=$Version pid=$PID"
  $deadline = (Get-Date).AddSeconds(30)
  while ((Get-Date) -lt $deadline) {
    if (Test-Path -LiteralPath $AbortFile) {
      Write-Log "aborted before install"
      exit 0
    }
    $alive = @(Get-Process -Name 'rabby-gui','rabby-daemon' -ErrorAction SilentlyContinue)
    if ($alive.Count -eq 0) { break }
    Start-Sleep -Milliseconds 200
  }
  if (Test-Path -LiteralPath $AbortFile) {
    Write-Log "aborted before install"
    exit 0
  }
  $alive = @(Get-Process -Name 'rabby-gui','rabby-daemon' -ErrorAction SilentlyContinue)
  if ($alive.Count -gt 0) {
    throw "Rabby is still running; installation aborted"
  }
  if ($Mode -eq 'installer') {
    if (-not (Test-Path -LiteralPath $Artifact)) { throw "installer artifact missing" }
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $Artifact
    if ($InstallRoot) {
      $psi.Arguments = "/S /D=$InstallRoot"
    } else {
      $psi.Arguments = "/S"
    }
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $proc = [System.Diagnostics.Process]::Start($psi)
    if (-not $proc.WaitForExit(300000)) { throw "installer timed out" }
    if ($proc.ExitCode -ne 0) { throw "installer exited with code $($proc.ExitCode)" }
    $targetDir = $InstallRoot
    if (-not $targetDir) {
      $reg = Get-ItemProperty -Path 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Rabby' -ErrorAction SilentlyContinue
      if ($reg -and $reg.InstallLocation) { $targetDir = $reg.InstallLocation }
      if (-not $targetDir) { $targetDir = Join-Path $env:LOCALAPPDATA 'Programs\Rabby' }
    }
    $candidate = Join-Path $targetDir 'rabby-gui.exe'
    if (Test-Path -LiteralPath $candidate) { $restartExe = $candidate }
  } elseif ($Mode -eq 'portable') {
    if (-not (Test-Path -LiteralPath $Artifact)) { throw "portable artifact missing" }
    if (-not $InstallRoot) { throw "install root missing" }
    $stage = Join-Path ([System.IO.Path]::GetTempPath()) ("rabby-update-" + [guid]::NewGuid().ToString('N'))
    $backup = Join-Path ([System.IO.Path]::GetTempPath()) ("rabby-backup-" + [guid]::NewGuid().ToString('N'))
    try {
      Expand-Archive -LiteralPath $Artifact -DestinationPath $stage -Force
      $src = Join-Path $stage 'Rabby'
      if (-not (Test-Path -LiteralPath $src)) { $src = $stage }
      New-Item -ItemType Directory -Force -Path $backup | Out-Null
      foreach ($rel in @('rabby-gui.exe','rabby-daemon.exe','bin\rabby.exe')) {
        $old = Join-Path $InstallRoot $rel
        if (Test-Path -LiteralPath $old) {
          $bak = Join-Path $backup $rel
          $bakDir = Split-Path -Parent $bak
          if (-not (Test-Path -LiteralPath $bakDir)) {
            New-Item -ItemType Directory -Force -Path $bakDir | Out-Null
          }
          Copy-Item -LiteralPath $old -Destination $bak -Force
        }
      }
      Get-ChildItem -LiteralPath $src -Force | ForEach-Object {
        if ($_.Name -ieq 'data') { return }
        $dest = Join-Path $InstallRoot $_.Name
        if ($_.PSIsContainer) {
          Copy-Tree $_.FullName $dest
        } else {
          Copy-Item -LiteralPath $_.FullName -Destination $dest -Force
        }
      }
      $restartExe = Join-Path $InstallRoot 'rabby-gui.exe'
      if (-not (Test-Path -LiteralPath $restartExe)) {
        throw "portable update did not produce rabby-gui.exe"
      }
      Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
    } catch {
      Write-Log "portable copy failed: $($_.Exception.Message)"
      foreach ($rel in @('rabby-gui.exe','rabby-daemon.exe','bin\rabby.exe')) {
        $bak = Join-Path $backup $rel
        if (Test-Path -LiteralPath $bak) {
          $dest = Join-Path $InstallRoot $rel
          $destDir = Split-Path -Parent $dest
          if (-not (Test-Path -LiteralPath $destDir)) {
            New-Item -ItemType Directory -Force -Path $destDir | Out-Null
          }
          Copy-Item -LiteralPath $bak -Destination $dest -Force -ErrorAction SilentlyContinue
        }
      }
      Remove-Item -LiteralPath $stage -Recurse -Force -ErrorAction SilentlyContinue
      Remove-Item -LiteralPath $backup -Recurse -Force -ErrorAction SilentlyContinue
      throw
    }
    Remove-Item -LiteralPath $backup -Recurse -Force -ErrorAction SilentlyContinue
  } else {
    throw "unknown update mode: $Mode"
  }
  Write-Log "install completed; result and relaunch for $restartExe"
  Write-Result 'installed' 'completed'
  Remove-Item -LiteralPath $Artifact -Force -ErrorAction SilentlyContinue
  if (-not (Restart-Gui $restartExe)) {
    throw "restarted GUI missing: $restartExe"
  }
} catch {
  $message = $_.Exception.Message
  Write-Log "ERROR: $message"
  Write-Result 'failed' $message
  if (-not (Restart-Gui $GuiExe)) {
    if ($restartExe -and $restartExe -ne $GuiExe) { [void](Restart-Gui $restartExe) }
  }
  exit 1
} finally {
  Remove-Item -LiteralPath $AbortFile -Force -ErrorAction SilentlyContinue
  Remove-Item -LiteralPath $PSCommandPath -Force -ErrorAction SilentlyContinue
}
"#;

/// Persist the helper script and spawn the detached PowerShell process.
/// The helper waits for Rabby processes to exit before touching any files.
pub fn spawn_update_helper(request: &InstallHelperRequest) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let _ = request;
        return Err("automatic installation is only supported on Windows".to_string());
    }
    #[cfg(windows)]
    {
        fs::create_dir_all(&request.script_dir).map_err(|err| err.to_string())?;
        if let Some(parent) = request.result_file.parent() {
            fs::create_dir_all(parent).map_err(|err| err.to_string())?;
        }
        let _ = fs::remove_file(&request.abort_file);
        let script_path = request
            .script_dir
            .join(format!("update-helper-{}.ps1", super::unique_id()));
        fs::write(&script_path, INSTALL_HELPER_PS1).map_err(|err| err.to_string())?;
        let mut cmd = std::process::Command::new("powershell.exe");
        cmd.args([
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-WindowStyle",
            "Hidden",
            "-File",
        ])
        .arg(&script_path)
        .arg("-Mode")
        .arg(request.kind.as_str())
        .arg("-Artifact")
        .arg(&request.artifact)
        .arg("-GuiExe")
        .arg(&request.layout.gui_exe)
        .arg("-ResultFile")
        .arg(&request.result_file)
        .arg("-LogFile")
        .arg(&request.log_file)
        .arg("-AbortFile")
        .arg(&request.abort_file)
        .arg("-Version")
        .arg(&request.version);
        // Installed builds keep their current install root; dev builds let
        // NSIS pick the registry/default location and resolve it afterwards.
        if !request.layout.dev_build {
            cmd.arg("-InstallRoot").arg(&request.layout.install_root);
        }
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            cmd.creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP);
        }
        let child = cmd.spawn().map_err(|err| err.to_string())?;
        // Dropping Child leaves the detached helper running.
        drop(child);
        Ok(())
    }
}

/// Signal the helper to abort before it installs anything.
pub fn write_abort_file(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, b"abort\n")
}

/// Ask Core to shut down gracefully over the local IPC socket.
///
/// A missing Core (not running) is treated as success; an RPC error means the
/// daemon is still alive and the caller must not proceed with installation.
pub fn shutdown_core_gracefully(socket: &str) -> Result<(), String> {
    let mut conn = match rabby_ipc::BlockingConnection::connect(socket) {
        Ok(conn) => conn,
        Err(rabby_ipc::IpcError::Io(err))
            if matches!(
                err.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(());
        }
        Err(err) => return Err(err.to_string()),
    };
    match conn.call(Request::SystemHello {
        client_name: "rabby-gui-updater".to_string(),
        client_source: ClientSource::Gui,
        protocol_version: PROTOCOL_VERSION,
    }) {
        Ok(Response::Hello { .. }) => {}
        Ok(Response::Error { code, message, .. }) => {
            return Err(format!("core hello rejected: {code}: {message}"));
        }
        Ok(_) => return Err("unexpected system.hello response".to_string()),
        Err(err) => return Err(err.to_string()),
    }
    match conn.call(Request::SystemShutdown) {
        Ok(Response::Ok) => Ok(()),
        Ok(Response::Error { code, message, .. }) => {
            Err(format!("core shutdown rejected: {code}: {message}"))
        }
        Ok(_) => Err("unexpected system.shutdown response".to_string()),
        Err(err) => Err(err.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_installed_installed_portable_and_dev_layouts() {
        let installed = Path::new("/opt/Rabby/rabby-gui.exe");
        let layout = detect_install_layout(installed).unwrap();
        assert_eq!(layout.install_root, PathBuf::from("/opt/Rabby"));
        assert_eq!(layout.gui_exe, installed);
        assert!(!layout.portable);
        assert!(!layout.dev_build);

        let bin = Path::new("/opt/Rabby/bin/rabby.exe");
        let layout = detect_install_layout(bin).unwrap();
        assert_eq!(layout.install_root, PathBuf::from("/opt/Rabby"));

        let dev = Path::new("/src/terminal/target/debug/rabby-gui.exe");
        let layout = detect_install_layout(dev).unwrap();
        assert!(layout.dev_build);
        assert!(!layout.portable);
        assert_eq!(preferred_artifact_kind(Some(&layout)), ArtifactKind::Installer);
    }

    #[test]
    fn portable_marker_selects_portable_zip_only_for_non_dev_builds() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join(rabby_paths::PORTABLE_MARKER), b"portable\n").unwrap();
        let exe = root.join("rabby-gui.exe");
        let layout = detect_install_layout(&exe).unwrap();
        assert!(layout.portable);
        assert_eq!(
            preferred_artifact_kind(Some(&layout)),
            ArtifactKind::PortableZip
        );

        // Dev binaries ignore a stray marker and never treat target dirs as portable installs.
        let dev_dir = dir.path().join("target").join("debug");
        fs::write(dev_dir.join(rabby_paths::PORTABLE_MARKER), b"portable\n").ok();
        let _ = dev_dir;
        let layout = detect_install_layout(Path::new(
            "/src/terminal/target/debug/rabby-gui.exe",
        ))
        .unwrap();
        assert!(!layout.portable);
        assert_eq!(preferred_artifact_kind(Some(&layout)), ArtifactKind::Installer);
        assert_eq!(preferred_artifact_kind(None), ArtifactKind::Installer);
    }

    #[test]
    fn helper_script_is_ascii_and_contains_expected_guards() {
        assert!(INSTALL_HELPER_PS1.is_ascii());
        for needle in [
            "param(",
            "$AbortFile",
            "/S /D=$InstallRoot",
            "Get-Process -Name 'rabby-gui','rabby-daemon'",
            "Write-Result 'installed' 'completed'",
            "Write-Result 'failed' $message",
            "Expand-Archive",
            "Copy-Tree",
            "if ($_.Name -ieq 'data') { return }",
            "Restart-Gui $restartExe",
            "Restart-Gui $GuiExe",
            "AddSeconds(30)",
        ] {
            assert!(
                INSTALL_HELPER_PS1.contains(needle),
                "helper script missing: {needle}"
            );
        }
        // Ensure the helper writes UTF-8 without BOM so Rust serde_json can parse it.
        assert!(INSTALL_HELPER_PS1.contains("UTF8Encoding]::new($false)"));
        assert!(!INSTALL_HELPER_PS1.contains("Set-Content -LiteralPath $ResultFile"));
    }

    #[test]
    fn helper_request_paths_are_under_state_dir_and_abort_file_creation_works() {
        let dir = tempfile::tempdir().unwrap();
        let layout = InstallLayout {
            gui_exe: dir.path().join("Rabby/rabby-gui.exe"),
            install_root: dir.path().join("Rabby"),
            portable: true,
            dev_build: false,
        };
        let request = InstallHelperRequest::new(
            ArtifactKind::PortableZip,
            dir.path().join("Rabby/updates/update.zip"),
            "0.2.0".into(),
            layout,
            dir.path(),
        );
        assert_eq!(request.result_file, dir.path().join("update-result.json"));
        assert_eq!(request.log_file, dir.path().join("update-install.log"));
        assert!(request.abort_file.starts_with(dir.path().join("updates")));
        assert!(request.abort_file.file_name().unwrap().to_string_lossy().contains("update-abort-"));
        write_abort_file(&request.abort_file).unwrap();
        assert!(request.abort_file.exists());
    }

    #[test]
    fn shutdown_core_with_no_running_core_is_ok() {
        // A unique socket name that cannot have a listener.
        let socket = format!("rabby-test-none-{}", super::super::unique_id());
        assert_eq!(shutdown_core_gracefully(&socket), Ok(()));
    }

    #[cfg(windows)]
    #[test]
    fn helper_script_parses_in_windows_powershell() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("helper.ps1");
        fs::write(&script, INSTALL_HELPER_PS1).unwrap();
        let check = format!(
            "$errors = $null; [void][System.Management.Automation.Language.Parser]::ParseFile('{}', [ref]$null, [ref]$errors); if ($errors -and $errors.Count -gt 0) {{ $errors | ForEach-Object {{ Write-Error $_.Message }}; exit 1 }}",
            script.display().to_string().replace('\'', "''")
        );
        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &check])
            .output();
        match output {
            Ok(output) => {
                assert!(
                    output.status.success(),
                    "PowerShell parse failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                );
            }
            Err(err) => panic!("failed to run powershell.exe: {err}"),
        }
    }

    #[cfg(windows)]
    #[test]
    fn helper_script_aborts_safely_when_abort_flag_is_present() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("helper.ps1");
        let artifact = dir.path().join("missing.exe");
        let gui = dir.path().join("missing-gui.exe");
        let result = dir.path().join("update-result.json");
        let log = dir.path().join("update-install.log");
        let abort = dir.path().join("abort.flag");
        fs::write(&script, INSTALL_HELPER_PS1).unwrap();
        fs::write(&abort, b"abort\n").unwrap();
        let output = std::process::Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-File",
            ])
            .arg(&script)
            .arg("-Mode")
            .arg("installer")
            .arg("-Artifact")
            .arg(&artifact)
            .arg("-GuiExe")
            .arg(&gui)
            .arg("-ResultFile")
            .arg(&result)
            .arg("-LogFile")
            .arg(&log)
            .arg("-AbortFile")
            .arg(&abort)
            .arg("-Version")
            .arg("0.2.0")
            .output()
            .expect("run helper");
        assert!(
            output.status.success(),
            "helper abort failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!result.exists(), "aborted helper must not write an install result");
        assert!(!artifact.exists());
        let log_text = fs::read_to_string(&log).unwrap_or_default();
        assert!(
            log_text.contains("aborted before install"),
            "helper log missing abort marker: {log_text}"
        );
        // `exit 0` inside try still executes the finally cleanup in PowerShell.
        assert!(!abort.exists(), "abort flag should be cleaned up");
    }
}
