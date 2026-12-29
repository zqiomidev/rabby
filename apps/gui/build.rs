//! Embed the Rabby application icon into `rabby-gui.exe` on Windows.
//!
//! GPUI's Windows backend loads the window/taskbar icon from resource id `1`,
//! so `assets/rabby.rc` maps that id to the multi-size `assets/rabby.ico`.

fn main() {
    println!("cargo:rerun-if-changed=assets/rabby.rc");
    println!("cargo:rerun-if-changed=assets/rabby.ico");
    #[cfg(windows)]
    {
        let _ = embed_resource::compile(
            "assets/rabby.rc",
            embed_resource::ParamsIncludeDirs([std::path::Path::new("assets")]),
        );
    }
}
