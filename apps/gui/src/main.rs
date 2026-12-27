//! GUI client entry point. GPUI is isolated behind the `gpu` feature.

fn main() {
    #[cfg(feature = "gpu")]
    dotterm_gui::gpu_app::run();

    #[cfg(not(feature = "gpu"))]
    {
        let client = dotterm_gui::ipc_client::IpcClient::default();
        println!(
            "gui: GPUI disabled (build with --features gpu); \
             protocol v{} IPC client skeleton ready",
            client.protocol_version
        );
    }
}

#[cfg(test)]
mod source_tests;
