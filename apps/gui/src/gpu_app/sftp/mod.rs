//! SFTP file sidebar: state, controller and rendered dock (docs/15 §6).

mod controller;
mod state;
mod view;

pub(super) use state::{clamp_width, SftpInputMode, SftpPanelState};

pub(in crate::gpu_app) use view::{render_sftp_dialog, render_sftp_dock, render_sftp_menus};
