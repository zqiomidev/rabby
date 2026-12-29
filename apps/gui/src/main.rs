//! GUI client entry point. GPUI is isolated behind the `gpu` feature.

// Windows GUI subsystem: launching `rabby-gui.exe` must not open a black
// console window. Test harnesses keep the console subsystem.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

fn main() {
    #[cfg(feature = "gpu")]
    rabby_gui::gpu_app::run();

    #[cfg(not(feature = "gpu"))]
    {
        let client = rabby_gui::ipc_client::IpcClient::default();
        println!(
            "gui: GPUI disabled (build with --features gpu); \
             protocol v{} IPC client skeleton ready",
            client.protocol_version
        );
    }
}

#[cfg(test)]
mod source_tests;
